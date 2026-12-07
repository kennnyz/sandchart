//! The app's settings over the store (ADR 0012): reading with defaults filled in, writing
//! one checked value, the one-time import of the old `localStorage` preferences, and the
//! event that tells every reader what changed.

use std::collections::HashMap;

use sandchart_core::settings::{self, LEGACY_IMPORTED, SETTINGS};
use sandchart_store::{Store, StoreError};
use serde_json::Value;
use tokio::sync::broadcast;

use crate::{Engine, EngineError, blocking};

/// Events kept for a slow reader; one that falls behind reads the settings again.
pub(crate) const EVENT_BUFFER: usize = 64;

/// Every setting the user can see, with its value, and whether the old preferences were
/// imported.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// In the order of [`SETTINGS`], without the `meta.` keys.
    pub values: Vec<(&'static str, Value)>,
    pub legacy_imported: bool,
}

/// The settings that changed, with their new values.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsChanged(pub Vec<(String, Value)>);

/// The stored value of every key of [`SETTINGS`], defaults filled in. A stored value that
/// no longer fits its kind reads as the default and is logged.
fn read(store: &Store) -> Result<HashMap<&'static str, Value>, StoreError> {
    let stored: HashMap<String, String> = store.settings()?.into_iter().collect();
    Ok(SETTINGS
        .iter()
        .map(|def| {
            let value = stored.get(def.key).and_then(|text| {
                let parsed = serde_json::from_str::<Value>(text)
                    .map_err(|e| e.to_string())
                    .and_then(|v| def.kind.check(def.key, &v).map(|()| v));
                parsed
                    .map_err(|e| eprintln!("the stored setting is ignored: {e}"))
                    .ok()
            });
            (def.key, value.unwrap_or_else(|| def.default_value()))
        })
        .collect())
}

fn settings_of(mut values: HashMap<&'static str, Value>) -> Settings {
    let legacy_imported = values.get(LEGACY_IMPORTED) == Some(&Value::Bool(true));
    Settings {
        values: SETTINGS
            .iter()
            .filter(|def| !settings::is_reserved(def.key))
            .filter_map(|def| Some((def.key, values.remove(def.key)?)))
            .collect(),
        legacy_imported,
    }
}

impl Engine {
    /// Every setting with its value.
    pub async fn settings(&self) -> Result<Settings, EngineError> {
        blocking(&self.shared.store, |s| read(s).map(settings_of)).await
    }

    /// Stores one setting and tells the readers. An unknown key, a value that does not fit
    /// and a key under `module.` or `meta.` are refused.
    pub async fn set_setting(&self, key: &str, value: Value) -> Result<(), EngineError> {
        if settings::is_reserved(key) {
            return Err(EngineError::Setting(format!(
                "the setting {key:?} cannot be written as a setting"
            )));
        }
        settings::check(key, &value).map_err(EngineError::Setting)?;
        let now = self.now_ms();
        let (stored_key, text) = (key.to_owned(), value.to_string());
        blocking(&self.shared.store, move |s| {
            s.set_settings(&[(&stored_key, &text)], now, false)
        })
        .await?;
        self.settings_changed(vec![(key.to_owned(), value)]);
        Ok(())
    }

    /// Imports the `localStorage` preferences of 0.7 (`old` holds the stored strings by
    /// their old keys) and returns the settings after it. Only the first call writes: the
    /// values and the mark that the import was done go in one transaction, and a setting
    /// that is already stored is kept.
    pub async fn import_legacy_settings(
        &self,
        old: HashMap<String, String>,
    ) -> Result<Settings, EngineError> {
        let now = self.now_ms();
        let (changed, after) = blocking(&self.shared.store, move |s| {
            let before = read(s)?;
            if before.get(LEGACY_IMPORTED) == Some(&Value::Bool(true)) {
                return Ok((Vec::new(), settings_of(before)));
            }
            let mut items = settings::import_legacy(|key| old.get(key).cloned());
            items.push((LEGACY_IMPORTED, Value::Bool(true)));
            let texts: Vec<String> = items.iter().map(|(_, v)| v.to_string()).collect();
            let rows: Vec<(&str, &str)> = items
                .iter()
                .zip(&texts)
                .map(|((key, _), text)| (*key, text.as_str()))
                .collect();
            let written = s.set_settings(&rows, now, true)?;
            let changed = items
                .into_iter()
                .zip(written)
                .filter(|((key, _), written)| *written && !settings::is_reserved(key))
                .map(|((key, value), _)| (key.to_owned(), value))
                .collect();
            Ok((changed, settings_of(read(s)?)))
        })
        .await?;
        self.settings_changed(changed);
        Ok(after)
    }

    /// Changes of the settings, as they are written.
    pub fn settings_events(&self) -> broadcast::Receiver<SettingsChanged> {
        self.settings.subscribe()
    }

    fn settings_changed(&self, changed: Vec<(String, Value)>) {
        if !changed.is_empty() {
            // No reader is not an error.
            let _ = self.settings.send(SettingsChanged(changed));
        }
    }
}
