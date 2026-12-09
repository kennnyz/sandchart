//! Settings through the engine: defaults, checked writes, the change event and the
//! one-time import of the old `localStorage` preferences.

use std::collections::HashMap;
use std::sync::Arc;

use sandchart_engine::{Engine, EngineError, Settings, SettingsChanged};
use sandchart_store::Store;
use serde_json::{Value, json};

const NOW: i64 = 1_700_000_000_000;

fn engine(dir: &tempfile::TempDir) -> Engine {
    Engine::open_with_clock(dir.path(), None, Vec::new(), Arc::new(|| NOW)).unwrap()
}

fn value(settings: &Settings, key: &str) -> Value {
    settings
        .values
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| panic!("no setting {key}"))
}

fn old(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn refused(result: Result<(), EngineError>) -> String {
    match result {
        Err(EngineError::Setting(message)) => message,
        other => panic!("expected a refused setting, got {other:?}"),
    }
}

#[tokio::test]
async fn a_new_database_gives_every_default_and_no_meta_key() {
    let dir = tempfile::tempdir().unwrap();
    let settings = engine(&dir).settings().await.unwrap();
    assert_eq!(
        settings,
        Settings {
            values: vec![
                ("appearance.theme", json!("dark")),
                ("appearance.language", json!("auto")),
                ("appearance.candles", json!("mono")),
                ("layout.watchlistVisible", json!(true)),
                ("chart.magnet", json!(false)),
                ("chart.type", json!("candles")),
                ("chart.heikinNoticeSeen", json!(false)),
                ("chart.volumeMode", json!("overlay")),
                ("chart.logScale", json!(false)),
                ("chart.countdown", json!(true)),
                ("chart.restoreLast", json!(true)),
                ("chart.lastInstrument", json!("")),
                ("chart.lastTimeframe", json!("1h")),
                ("chart.typeToSearch", json!(true)),
                ("chart.snapshotMark", json!(true)),
                ("chart.snapshotAlerts", json!(false)),
                ("chart.legendPrices", json!(true)),
                ("chart.legendIndicatorValues", json!(true)),
                ("replay.qtyMode", json!("qty")),
                ("replay.resultsCollapsed", json!(false)),
                ("replay.closedTradesShown", json!(true)),
                ("toolbar.linesTool", json!("trend")),
                ("toolbar.positionsTool", json!("long")),
                ("toolbar.notesTool", json!("text")),
                ("alerts.sound", json!(true)),
                ("alerts.volume", json!(70)),
                ("hints.logLine", json!(true)),
                ("updates.auto", json!(true)),
            ],
            legacy_imported: false,
        }
    );
}

#[tokio::test]
async fn a_write_is_stored_and_told_to_the_readers() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(&dir);
    let mut events = engine.settings_events();
    engine
        .set_setting("appearance.theme", json!("light"))
        .await
        .unwrap();
    assert_eq!(
        events.try_recv().unwrap(),
        SettingsChanged(vec![("appearance.theme".to_owned(), json!("light"))])
    );
    assert_eq!(
        value(&engine.settings().await.unwrap(), "appearance.theme"),
        json!("light")
    );
    drop(engine);
    // It is in the file, not only in memory.
    let store = Store::open(&dir.path().join("sandchart.db")).unwrap();
    assert_eq!(
        store.settings().unwrap(),
        [("appearance.theme".to_owned(), "\"light\"".to_owned())]
    );
}

#[tokio::test]
async fn unknown_unfit_and_reserved_keys_are_refused_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(&dir);
    let mut events = engine.settings_events();
    assert_eq!(
        refused(engine.set_setting("chart.gridd", json!(true)).await),
        "unknown setting \"chart.gridd\""
    );
    assert_eq!(
        refused(engine.set_setting("appearance.theme", json!("blue")).await),
        "the setting \"appearance.theme\" must be one of \"dark\", \"light\""
    );
    for key in ["module.binance.enabled", "meta.legacyImported"] {
        assert_eq!(
            refused(engine.set_setting(key, json!(true)).await),
            format!("the setting {key:?} cannot be written as a setting")
        );
    }
    assert!(events.try_recv().is_err());
    drop(engine);
    let store = Store::open(&dir.path().join("sandchart.db")).unwrap();
    assert_eq!(store.settings().unwrap(), vec![]);
}

#[tokio::test]
async fn a_stored_value_that_does_not_fit_reads_as_the_default() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut store = Store::open(&dir.path().join("sandchart.db")).unwrap();
        store
            .set_settings(
                &[
                    ("appearance.theme", "\"blue\""),
                    ("chart.magnet", "not json"),
                    ("replay.qtyMode", "\"quote\""),
                    ("some.later.key", "1"),
                ],
                1,
                false,
            )
            .unwrap();
    }
    let settings = engine(&dir).settings().await.unwrap();
    assert_eq!(value(&settings, "appearance.theme"), json!("dark"));
    assert_eq!(value(&settings, "chart.magnet"), json!(false));
    assert_eq!(value(&settings, "replay.qtyMode"), json!("quote"));
    assert_eq!(settings.values.len(), 28);
}

#[tokio::test]
async fn the_legacy_import_writes_once_and_keeps_what_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(&dir);
    engine
        .set_setting("chart.magnet", json!(false))
        .await
        .unwrap();
    let mut events = engine.settings_events();

    let after = engine
        .import_legacy_settings(old(&[
            ("sandchart.theme", "light"),
            ("sandchart.lang", "de"),
            ("sandchart.drawings.magnet", "1"),
            ("sandchart.updates.auto", "0"),
            ("sandchart.other", "x"),
        ]))
        .await
        .unwrap();
    assert!(after.legacy_imported);
    assert_eq!(value(&after, "appearance.theme"), json!("light"));
    assert_eq!(value(&after, "appearance.language"), json!("auto"));
    assert_eq!(
        value(&after, "chart.magnet"),
        json!(false),
        "a stored setting is kept"
    );
    assert_eq!(value(&after, "updates.auto"), json!(false));
    assert_eq!(
        events.try_recv().unwrap(),
        SettingsChanged(vec![
            ("appearance.theme".to_owned(), json!("light")),
            ("updates.auto".to_owned(), json!(false)),
        ])
    );

    // A second call changes nothing, whatever it brings.
    let again = engine
        .import_legacy_settings(old(&[
            ("sandchart.theme", "dark"),
            ("sandchart.replay.qtyMode", "quote"),
        ]))
        .await
        .unwrap();
    assert_eq!(again, after);
    assert!(events.try_recv().is_err());
    assert_eq!(engine.settings().await.unwrap(), after);
}

#[tokio::test]
async fn an_import_of_nothing_still_marks_it_done() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(&dir);
    let mut events = engine.settings_events();
    let after = engine.import_legacy_settings(HashMap::new()).await.unwrap();
    assert!(after.legacy_imported);
    assert!(events.try_recv().is_err(), "no visible setting changed");
    assert!(engine.settings().await.unwrap().legacy_imported);
}
