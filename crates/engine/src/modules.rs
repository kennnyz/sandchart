//! Which modules are on (ADR 0012), and what follows from it: the providers that exist,
//! the hosts the gate allows, the live streams that run and the alerts that are armed.
//!
//! A module that is off has no provider in the process and none of its hosts in the gate.
//! Its cached candles, instruments, drawings and alerts stay.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use sandchart_core::module::{ModuleDef, Switch};
use sandchart_core::settings::{module_consent_key, module_enabled_key};
use sandchart_data::Provider;
use sandchart_data::net::{Endpoint, HostGate};
use sandchart_store::{Store, StoreError};
use tokio::sync::{broadcast, watch};

use crate::alerts::AlertEvent;
use crate::{Engine, EngineError, blocking};

/// How often [`Engine::run_modules`] looks for a switch made by another process.
const CHECK: Duration = Duration::from_secs(2);

/// Builds the providers of a module behind the engine's gate; called when the module is
/// turned on. `sandchart_data::modules::providers` is the app's.
pub type ProviderBuilder =
    Arc<dyn Fn(&str, &Arc<HostGate>) -> Vec<Arc<dyn Provider>> + Send + Sync>;

/// What serves a source.
pub(crate) enum Access {
    Provider(Arc<dyn Provider>),
    /// No provider at all (CSV): the cache is everything there is.
    CacheOnly,
    /// The source belongs to a module that is off.
    Off {
        module: &'static str,
    },
}

impl Access {
    /// The provider, for a caller that treats an off module like a source without one.
    pub(crate) fn provider(self) -> Option<Arc<dyn Provider>> {
        match self {
            Access::Provider(p) => Some(p),
            Access::CacheOnly | Access::Off { .. } => None,
        }
    }
}

/// A module and its state, for the settings window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModuleInfo {
    pub def: &'static ModuleDef,
    pub enabled: bool,
    /// Cached candles of the module's sources.
    pub candles: u64,
}

/// A module was turned on or off, or its data was cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModulesChanged;

#[derive(Default)]
struct State {
    /// Ids of the modules that are on.
    on: Vec<&'static str>,
    providers: HashMap<String, Arc<dyn Provider>>,
}

pub(crate) struct Modules {
    registry: &'static [&'static ModuleDef],
    /// `None` for an engine opened with fixed providers: it has no modules to switch.
    build: Option<ProviderBuilder>,
    gate: Arc<HostGate>,
    state: RwLock<State>,
    /// Counts the changes of `state`; live streams wait on it.
    version: watch::Sender<u64>,
    events: broadcast::Sender<ModulesChanged>,
    /// Held by a switch, a clearing and a re-read, so they run one at a time. Holds the
    /// store's `data_version` at the last re-read.
    turn: tokio::sync::Mutex<Option<u32>>,
}

impl Modules {
    /// No modules: exactly these providers, always.
    pub(crate) fn fixed(providers: Vec<Arc<dyn Provider>>) -> Modules {
        let modules = Modules::new(&[], None);
        modules
            .state
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .providers = by_source(providers);
        modules
    }

    /// The modules of `registry`, all off until [`Modules::apply`].
    pub(crate) fn new(
        registry: &'static [&'static ModuleDef],
        build: Option<ProviderBuilder>,
    ) -> Modules {
        Modules {
            registry,
            build,
            gate: Arc::default(),
            state: RwLock::default(),
            version: watch::channel(0).0,
            events: broadcast::channel(16).0,
            turn: tokio::sync::Mutex::default(),
        }
    }

    fn def(&self, id: &str) -> Option<&'static ModuleDef> {
        self.registry.iter().copied().find(|m| m.id == id)
    }

    fn on(&self) -> Vec<&'static str> {
        self.state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .on
            .clone()
    }

    /// The modules that are on by what `store` holds and their switches.
    fn stored_on(&self, store: &Store) -> Result<Vec<&'static str>, StoreError> {
        let stored = store.settings()?;
        Ok(self
            .registry
            .iter()
            .filter(|m| {
                let value = |key| stored.iter().find(|(k, _)| *k == key).map(|(_, v)| v);
                let enabled = value(module_enabled_key(m.id)).and_then(|v| v.parse().ok());
                let consent = value(module_consent_key(m.id)).and_then(|v| v.parse().ok());
                m.enabled(enabled) && (m.switch != Switch::OptIn || consent == Some(m.rev))
            })
            .map(|m| m.id)
            .collect())
    }

    /// Makes exactly the modules `on` be on. The gate changes first, so no request to a
    /// host of a module that goes off starts after this call began. A module that stays on
    /// keeps its providers.
    fn apply(&self, on: Vec<&'static str>) {
        let Some(build) = &self.build else { return };
        let defs = || self.registry.iter().copied().filter(|m| on.contains(&m.id));
        self.gate
            .set(defs().flat_map(|m| m.hosts.iter().map(Endpoint::from)));
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let mut providers = HashMap::new();
        for m in defs() {
            if state.on.contains(&m.id) {
                for source in m.sources {
                    if let Some((source, p)) = state.providers.remove_entry(*source) {
                        providers.insert(source, p);
                    }
                }
            } else {
                providers.extend(by_source(build(m.id, &self.gate)));
            }
        }
        *state = State { on, providers };
        drop(state);
        self.version.send_modify(|v| *v += 1);
    }

    pub(crate) fn access(&self, source: &str) -> Access {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(p) = state.providers.get(source) {
            return Access::Provider(Arc::clone(p));
        }
        match self.registry.iter().find(|m| m.sources.contains(&source)) {
            Some(m) if !state.on.contains(&m.id) => Access::Off { module: m.id },
            _ => Access::CacheOnly,
        }
    }

    /// The sources of the modules that are off.
    pub(crate) fn off_sources(&self) -> HashSet<&'static str> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        self.registry
            .iter()
            .filter(|m| !state.on.contains(&m.id))
            .flat_map(|m| m.sources.iter().copied())
            .collect()
    }

    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    /// Returns when the module of `source` is off. `changes` is from [`Modules::changes`].
    pub(crate) async fn until_off(&self, source: &str, changes: &mut watch::Receiver<u64>) {
        loop {
            if matches!(self.access(source), Access::Off { .. }) {
                return;
            }
            if changes.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }
}

fn by_source(providers: Vec<Arc<dyn Provider>>) -> HashMap<String, Arc<dyn Provider>> {
    providers
        .into_iter()
        .map(|p| (p.source().to_owned(), p))
        .collect()
}

impl Engine {
    /// The gate every provider of a module is behind: it allows the hosts of the modules
    /// that are on. The updater's client asks it too.
    pub fn gate(&self) -> Arc<HostGate> {
        Arc::clone(&self.shared.modules.gate)
    }

    /// The id of the module of `source` when it is off.
    pub fn module_off(&self, source: &str) -> Option<&'static str> {
        match self.shared.modules.access(source) {
            Access::Off { module } => Some(module),
            Access::Provider(_) | Access::CacheOnly => None,
        }
    }

    /// Tells when a module was switched or cleared, here or by another process.
    pub fn module_events(&self) -> broadcast::Receiver<ModulesChanged> {
        self.shared.modules.events.subscribe()
    }

    /// Every module in the order of the registry.
    pub async fn modules(&self) -> Result<Vec<ModuleInfo>, EngineError> {
        let modules = Arc::clone(&self.shared.modules);
        let on = modules.on();
        blocking(&self.shared.store, move |s| {
            modules
                .registry
                .iter()
                .map(|def| {
                    Ok(ModuleInfo {
                        def,
                        enabled: on.contains(&def.id),
                        candles: s.candle_count(def.sources)?,
                    })
                })
                .collect()
        })
        .await
    }

    /// Turns module `id` on or off, at once: its providers appear or go, its hosts enter
    /// or leave the gate, its live streams end and the alerts of its pairs wait. The
    /// choice is stored. A module with a fixed switch is refused.
    pub async fn set_module_enabled(&self, id: &str, on: bool) -> Result<(), EngineError> {
        self.set_module_enabled_with_consent(id, on, None).await
    }

    /// Включает opt-in модуль после подтверждения списка адресов текущей ревизии.
    pub async fn set_module_enabled_with_consent(
        &self,
        id: &str,
        on: bool,
        consent_rev: Option<u16>,
    ) -> Result<(), EngineError> {
        let modules = &self.shared.modules;
        let def = modules
            .def(id)
            .ok_or_else(|| EngineError::Module(format!("no module {id:?}")))?;
        if def.switch == Switch::Fixed {
            return Err(EngineError::Module(format!(
                "the module {id:?} is always on"
            )));
        }
        let _turn = modules.turn.lock().await;
        let before = modules.on();
        if before.contains(&def.id) == on {
            return Ok(());
        }
        let needs_consent = on && def.switch == Switch::OptIn;
        if needs_consent && consent_rev != Some(def.rev) {
            return Err(EngineError::Module(format!(
                "confirm the network hosts of module {id:?} revision {}",
                def.rev
            )));
        }
        let mut after = before.clone();
        after.retain(|m| *m != def.id);
        if on {
            after.push(def.id);
        } else {
            // Nothing goes to its hosts from here on, also when the write below fails
            // half-way; a failed write puts the module back.
            modules.apply(after.clone());
        }
        let (key, now) = (module_enabled_key(def.id), self.now_ms());
        let value = if on { "true" } else { "false" };
        let written = blocking(&self.shared.store, move |s| {
            let consent_key = module_consent_key(def.id);
            let revision = def.rev.to_string();
            let mut rows = vec![(key.as_str(), value)];
            if needs_consent {
                rows.push((consent_key.as_str(), revision.as_str()));
            }
            s.set_settings(&rows, now, false)
        })
        .await;
        match written {
            Ok(_) if on => modules.apply(after),
            Ok(_) => {}
            Err(e) => {
                modules.apply(before);
                return Err(e);
            }
        }
        self.modules_changed().await;
        Ok(())
    }

    /// Deletes the cached candles of module `id`, which must be off so that no live stream
    /// writes meanwhile; returns how many went. Instruments, the watchlist, drawings and
    /// alerts stay.
    pub async fn clear_module_data(&self, id: &str) -> Result<u64, EngineError> {
        let modules = &self.shared.modules;
        let def = modules
            .def(id)
            .ok_or_else(|| EngineError::Module(format!("no module {id:?}")))?;
        let _turn = modules.turn.lock().await;
        if modules.on().contains(&def.id) {
            return Err(EngineError::Module(format!(
                "turn the module {id:?} off before its data is cleared"
            )));
        }
        let removed = blocking(&self.shared.store, |s| s.delete_market_data(def.sources)).await?;
        self.shared.drop_bars_of(def.sources);
        let _ = modules.events.send(ModulesChanged);
        Ok(removed)
    }

    /// Follows a switch another process made: re-reads the stored states when the database
    /// changed since the last call. The app runs it in [`Engine::run_modules`]; a process
    /// without that loop calls it before it uses a provider.
    pub async fn sync_modules(&self) -> Result<(), EngineError> {
        let modules = Arc::clone(&self.shared.modules);
        if modules.build.is_none() {
            return Ok(());
        }
        let mut seen = modules.turn.lock().await;
        let (was, reader) = (*seen, Arc::clone(&modules));
        let (version, stored) = blocking(&self.shared.store, move |s| {
            let version = s.data_version()?;
            let stored = match was == Some(version) {
                true => None,
                false => Some(reader.stored_on(s)?),
            };
            Ok((version, stored))
        })
        .await?;
        *seen = Some(version);
        let Some(mut stored) = stored else {
            return Ok(());
        };
        let mut on = modules.on();
        stored.sort_unstable();
        on.sort_unstable();
        if stored != on {
            modules.apply(stored);
            self.modules_changed().await;
        }
        Ok(())
    }

    /// Keeps the modules in step with switches made by another process (the MCP server
    /// does not switch, a second copy of the app can). Runs until the engine's runtime
    /// stops; spawn it once.
    pub async fn run_modules(&self) {
        loop {
            if let Err(e) = self.sync_modules().await {
                eprintln!("cannot re-read the modules: {e}");
            }
            tokio::time::sleep(CHECK).await;
        }
    }

    /// The modules that are on changed: the alerts are armed again without the pairs of
    /// the ones that are off, and the listeners are told.
    async fn modules_changed(&self) {
        self.shared
            .alerts
            .set_off(self.shared.modules.off_sources());
        match self.store_and_reload(|_| Ok(())).await {
            Ok(()) => self.shared.alerts.send(AlertEvent::Changed),
            Err(e) => eprintln!("cannot re-arm the alerts: {e}"),
        }
        let _ = self.shared.modules.events.send(ModulesChanged);
    }

    /// Reads which modules are on from the store; called once when the engine opens.
    pub(crate) fn load_modules(&self) -> Result<(), EngineError> {
        let modules = &self.shared.modules;
        let on = modules.stored_on(&crate::lock(&self.shared.store))?;
        modules.apply(on);
        self.shared.alerts.set_off(modules.off_sources());
        Ok(())
    }
}
