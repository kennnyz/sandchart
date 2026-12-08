//! The Sandchart engine: ties the SQLite store and the data providers together.
//!
//! * [`Engine::load_chart`] serves candles cache-first and fetches pages on demand.
//! * [`Engine::subscribe_live`] streams live candles and backfills gaps after reconnects.
//! * [`Engine::import_csv`] loads local files as the `csv` source.
//! * [`Engine::drawings`] and [`Engine::save_drawing`] keep the chart drawings.
//! * [`Engine::replay_start`] and the other `replay_*` methods run one replay session.
//! * [`Engine::set_alert`] and [`Engine::run_alerts`] keep price and line alerts.
//! * [`Engine::agent_publish`] writes an agent's session; [`Engine::replay_follow`] and
//!   [`Engine::run_follow`] show one written by another process.
//! * [`Engine::settings`] and [`Engine::set_setting`] keep the app's settings.
//! * [`Engine::modules`] and [`Engine::set_module_enabled`] turn the modules on and off.

mod agent;
mod alerts;
mod chart;
mod csv_import;
mod drawings;
mod indicators;
mod live;
mod modules;
mod replay;
mod settings;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use sandchart_core::module::ModuleDef;
use sandchart_core::{DecimalError, Instrument, InstrumentId};
use sandchart_data::{DayChange, Provider, ProviderError};
use sandchart_indicators::{Limits, Runtime};
use sandchart_store::{Store, StoreError};
use tokio::sync::{broadcast, watch};

pub use agent::{FOLLOW_CHECK, FOLLOW_NOTE_DWELL, FOLLOW_STALE, FollowEvent};
pub use alerts::{AlertEvent, MAX_LIVE_STREAMS};
pub use chart::ChartPage;
pub use indicators::{
    Computed, FailedIndicator, IndicatorInfo, IndicatorList, IndicatorStats, Inspection, Instance,
    InstanceResult, MAX_INDICATOR_BARS, host_params,
};
pub use live::{ConnectionState, LiveEvent, LiveHandle};
pub use modules::{ModuleInfo, ModulesChanged, ProviderBuilder};
pub use replay::{
    Candidate, FollowStatus, MAX_STEP_UNTIL, Mark, REPLAY_CONTEXT, ReplayState, StepOutcome,
    Stopped, Until,
};
pub use sandchart_store::AgentSessionRow;
pub use settings::{Settings, SettingsChanged};

/// Candles per provider request and per chart page.
pub const PAGE: u16 = 1000;

/// Binance `ticker/24hr` accepts at most this many symbols per call.
const QUOTES_CHUNK: usize = 100;

/// Source name of instruments imported from CSV files.
pub const CSV_SOURCE: &str = "csv";

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("no data source named {0:?}")]
    UnknownSource(String),
    #[error("unknown instrument {}/{}", .0.source, .0.symbol)]
    UnknownInstrument(InstrumentId),
    #[error("CSV import failed: {0}")]
    Csv(String),
    #[error("number out of range: {0}")]
    Decimal(#[from] DecimalError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("background task failed: {0}")]
    Task(String),
    #[error("live updates need a running tokio runtime")]
    NoRuntime,
    #[error("{0}")]
    Indicator(String),
    /// A drawing or position the UI sent breaks a rule.
    #[error("{0}")]
    Drawing(String),
    /// A replay command, file or request was refused.
    #[error("{0}")]
    Replay(String),
    /// An alert the UI sent breaks a rule, or cannot be armed.
    #[error("{0}")]
    Alert(String),
    /// A setting that is unknown, does not fit its kind or is not the UI's to write.
    #[error("{0}")]
    Setting(String),
    /// A module switch or clearing that was refused.
    #[error("{0}")]
    Module(String),
    /// The source belongs to a module that is off: nothing is asked from it.
    #[error("the module {module:?} is off; turn it on in the settings")]
    ModuleOff { module: &'static str },
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// What decides the connection state: streams with an unfilled gap, failed REST calls,
/// and whether anything has answered yet.
#[derive(Default)]
struct ConnectionInputs {
    gaps: usize,
    offline: bool,
    contacted: bool,
}

/// Shared pieces the background live tasks need as well.
#[derive(Clone)]
pub(crate) struct Shared {
    pub store: Arc<Mutex<Store>>,
    connection: Arc<watch::Sender<ConnectionState>>,
    inputs: Arc<Mutex<ConnectionInputs>>,
    /// Bars of the open chart for indicators; see `indicators.rs` for the lock order.
    bars: Arc<Mutex<indicators::BarState>>,
    /// The open replay, if any; its instrument's live events are held back.
    replay: Arc<Mutex<Option<replay::Session>>>,
    /// Armed alerts and the live streams that feed them.
    alerts: Arc<alerts::Hub>,
    /// The modules that are on and their providers.
    pub(crate) modules: Arc<modules::Modules>,
    clock: Clock,
}

pub struct Engine {
    shared: Shared,
    clock: Clock,
    indicators: indicators::Service,
    /// A second process has no live stream to bring the newest stored candle up to date: it
    /// may be one that was still forming when it was stored, so a load of the newest page
    /// always asks the provider (one request).
    refresh_newest: bool,
    /// The last `updated_at` written per agent session id, so the next is strictly greater.
    /// Held across a whole publish, so writes of one id happen in the order of their snapshots.
    agent_updates: tokio::sync::Mutex<HashMap<String, i64>>,
    /// The loop that follows an agent's session ([`Engine::run_follow`]).
    follow: agent::FollowHub,
    /// Changes of the settings ([`Engine::settings_events`]).
    settings: broadcast::Sender<settings::SettingsChanged>,
    /// Held by a test to stop [`Engine::replay_mark`] between its module check and its append.
    #[cfg(test)]
    pub(crate) mark_gate: tokio::sync::RwLock<()>,
}

/// Locks the store; a poisoned lock is safe to reuse because every store write is a transaction.
pub(crate) fn lock(store: &Mutex<Store>) -> std::sync::MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs a store operation on the blocking thread pool.
pub(crate) async fn blocking<T, F>(store: &Arc<Mutex<Store>>, f: F) -> Result<T, EngineError>
where
    T: Send + 'static,
    F: FnOnce(&mut Store) -> Result<T, StoreError> + Send + 'static,
{
    let store = Arc::clone(store);
    tokio::task::spawn_blocking(move || f(&mut lock(&store)))
        .await
        .map_err(|e| EngineError::Task(e.to_string()))?
        .map_err(EngineError::from)
}

/// Runs CPU-heavy work on the blocking pool, off the async runtime's threads.
pub(crate) async fn spawn_blocking<T, F>(f: F) -> Result<T, EngineError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, EngineError> + Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| EngineError::Task(e.to_string()))?
}

impl Shared {
    /// Applies `f` to the inputs and publishes the derived state if it changed.
    fn update(&self, f: impl FnOnce(&mut ConnectionInputs)) {
        let mut inputs = self.inputs.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut inputs);
        let state = if inputs.offline {
            ConnectionState::Offline
        } else if inputs.gaps > 0 {
            ConnectionState::Reconnecting
        } else if !inputs.contacted {
            ConnectionState::Connecting
        } else {
            ConnectionState::Connected
        };
        self.connection.send_if_modified(|s| {
            let changed = *s != state;
            *s = state;
            changed
        });
    }

    /// Reflects a failed provider call in the connection state. Any other error than a
    /// network one is an answer from the exchange, so it counts as contact.
    pub(crate) fn note_error(&self, err: &ProviderError) {
        // A request the host gate refused was never sent: it says nothing about the network.
        if matches!(err, ProviderError::HostNotAllowed { .. }) {
            return;
        }
        if matches!(
            err,
            ProviderError::Network(_) | ProviderError::Blocked { .. }
        ) {
            self.update(|i| i.offline = true);
        } else {
            self.update(|i| i.contacted = true);
        }
    }

    /// A successful REST call or live message proves the network is up.
    pub(crate) fn note_ok(&self) {
        self.update(|i| {
            i.offline = false;
            i.contacted = true;
        });
    }

    pub(crate) fn gap_opened(&self) {
        self.update(|i| i.gaps += 1);
    }

    pub(crate) fn gap_closed(&self) {
        self.update(|i| i.gaps = i.gaps.saturating_sub(1));
    }
}

impl Engine {
    /// Opens `data_dir/sandchart.db` and registers the providers by their source name.
    /// Installed indicators live in `data_dir/indicators`; compiled modules are cached in
    /// `cache_dir` when given. Returns at once: indicators load in the background.
    pub fn open(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        providers: Vec<Arc<dyn Provider>>,
    ) -> Result<Engine, EngineError> {
        Self::open_with_clock(data_dir, cache_dir, providers, Arc::new(system_now_ms))
    }

    /// Like [`Engine::open`] with an explicit clock (milliseconds since the Unix epoch).
    pub fn open_with_clock(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        providers: Vec<Arc<dyn Provider>>,
        clock: Clock,
    ) -> Result<Engine, EngineError> {
        let runtime = Runtime::new(Limits::default(), cache_dir.map(Path::to_path_buf))
            .map_err(|e| format!("the indicator runtime could not start: {e}"));
        Self::open_with_runtime(
            data_dir,
            modules::Modules::fixed(providers),
            clock,
            runtime,
            true,
        )
    }

    /// Like [`Engine::open`] with the modules of `registry` in place of fixed providers:
    /// the ones the stored settings and their switches say are on get their providers
    /// from `build`, behind [`Engine::gate`]. The app opens its engine this way.
    pub fn open_modules(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        registry: &'static [&'static ModuleDef],
        build: ProviderBuilder,
    ) -> Result<Engine, EngineError> {
        Self::open_registry(data_dir, cache_dir, registry, build, true)
    }

    /// [`Engine::open_modules`] for a second process next to the app, as
    /// [`Engine::open_secondary`] is to [`Engine::open`]. It calls
    /// [`Engine::sync_modules`] before it uses a provider.
    pub fn open_modules_secondary(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        registry: &'static [&'static ModuleDef],
        build: ProviderBuilder,
    ) -> Result<Engine, EngineError> {
        Self::open_registry(data_dir, cache_dir, registry, build, false)
    }

    fn open_registry(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        registry: &'static [&'static ModuleDef],
        build: ProviderBuilder,
        housekeeping: bool,
    ) -> Result<Engine, EngineError> {
        let runtime = Runtime::new(Limits::default(), cache_dir.map(Path::to_path_buf))
            .map_err(|e| format!("the indicator runtime could not start: {e}"));
        let engine = Self::open_with_runtime(
            data_dir,
            modules::Modules::new(registry, Some(build)),
            Arc::new(system_now_ms),
            runtime,
            housekeeping,
        )?;
        engine.load_modules()?;
        Ok(engine)
    }

    /// Like [`Engine::open`] for a second process next to the app on the same data folder,
    /// such as the MCP server: it reads and writes the same database and loads the same
    /// indicators, but never deletes module files or prunes the compiled-module cache,
    /// because the app may be installing a module at that moment. A database an older app
    /// left at an older schema version is refused, not upgraded. With no live stream of its
    /// own, a load of the newest candles always asks the provider. It does not need
    /// [`Engine::run_alerts`]: the app evaluates the alerts.
    pub fn open_secondary(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        providers: Vec<Arc<dyn Provider>>,
    ) -> Result<Engine, EngineError> {
        Self::open_secondary_with_clock(data_dir, cache_dir, providers, Arc::new(system_now_ms))
    }

    /// Like [`Engine::open_secondary`] with an explicit clock (milliseconds since the Unix
    /// epoch), so tests of a second process agree on "now".
    pub fn open_secondary_with_clock(
        data_dir: &Path,
        cache_dir: Option<&Path>,
        providers: Vec<Arc<dyn Provider>>,
        clock: Clock,
    ) -> Result<Engine, EngineError> {
        let runtime = Runtime::new(Limits::default(), cache_dir.map(Path::to_path_buf))
            .map_err(|e| format!("the indicator runtime could not start: {e}"));
        Self::open_with_runtime(
            data_dir,
            modules::Modules::fixed(providers),
            clock,
            runtime,
            false,
        )
    }

    /// Opens the engine with an indicator runtime that may have failed to start: then
    /// charts still work and every indicator method returns that error. `housekeeping`
    /// lets the indicator loader delete unused module files and compiled modules.
    fn open_with_runtime(
        data_dir: &Path,
        modules: modules::Modules,
        clock: Clock,
        runtime: Result<Runtime, String>,
        housekeeping: bool,
    ) -> Result<Engine, EngineError> {
        let path = data_dir.join("sandchart.db");
        // A second process never upgrades the app's database: an older app could then no
        // longer open it.
        let store = if housekeeping {
            Store::open(&path)?
        } else {
            Store::open_existing(&path)?
        };
        let store = Arc::new(Mutex::new(store));
        let indicators =
            indicators::Service::start(data_dir, runtime, Arc::clone(&store), housekeeping);
        let (connection, _) = watch::channel(ConnectionState::Connecting);
        Ok(Engine {
            shared: Shared {
                store,
                connection: Arc::new(connection),
                inputs: Arc::default(),
                bars: Arc::default(),
                replay: Arc::default(),
                alerts: Arc::default(),
                modules: Arc::new(modules),
                clock: clock.clone(),
            },
            clock,
            indicators,
            refresh_newest: !housekeeping,
            agent_updates: tokio::sync::Mutex::default(),
            #[cfg(test)]
            mark_gate: tokio::sync::RwLock::default(),
            follow: agent::FollowHub::default(),
            settings: broadcast::channel(settings::EVENT_BUFFER).0,
        })
    }

    pub(crate) fn provider(&self, source: &str) -> modules::Access {
        self.shared.modules.access(source)
    }

    /// The engine's clock: milliseconds since the Unix epoch.
    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    /// Downloads the instrument list of `source` into the store; returns how many were stored.
    pub async fn sync_instruments(&self, source: &str) -> Result<usize, EngineError> {
        let provider = match self.provider(source) {
            modules::Access::Provider(p) => p,
            modules::Access::Off { module } => return Err(EngineError::ModuleOff { module }),
            modules::Access::CacheOnly => {
                return Err(EngineError::UnknownSource(source.to_owned()));
            }
        };
        let items = match provider.instruments().await {
            Ok(items) => items,
            Err(e) => {
                self.shared.note_error(&e);
                return Err(e.into());
            }
        };
        self.shared.note_ok();
        let n = items.len();
        // A new tick size changes the levels of armed alerts: they are armed again from it.
        let changed = self
            .store_and_reload(move |s| s.upsert_instruments(&items))
            .await?;
        for (old, new) in &changed {
            eprintln!(
                "the scales of {}/{} changed from {}/{} to {}/{} decimals (price/quantity): its cached candles were deleted",
                new.id.source,
                new.id.symbol,
                old.price_scale,
                old.qty_scale,
                new.price_scale,
                new.qty_scale
            );
            self.shared.drop_bars_for(&new.id);
        }
        Ok(n)
    }

    /// Instruments whose symbol contains `query`; the pairs of a module that is off are
    /// left out.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Instrument>, EngineError> {
        let off: Vec<&str> = self.shared.modules.off_sources().into_iter().collect();
        Ok(lock(&self.shared.store).search_instruments(query, limit, &off)?)
    }

    pub fn watchlist(&self) -> Result<Vec<InstrumentId>, EngineError> {
        Ok(lock(&self.shared.store).watchlist()?)
    }

    pub fn set_watchlist(&self, ids: &[InstrumentId]) -> Result<(), EngineError> {
        Ok(lock(&self.shared.store).set_watchlist(ids)?)
    }

    /// 24 h changes for the whole watchlist: one provider call per source (per 100 symbols).
    /// `csv` instruments, unknown instruments, sources without a provider and the ones of
    /// a module that is off are skipped.
    pub async fn watchlist_quotes(&self) -> Result<Vec<DayChange>, EngineError> {
        let by_source = blocking(&self.shared.store, |s| {
            let mut groups: Vec<(String, Vec<Instrument>)> = Vec::new();
            for id in s.watchlist()? {
                if id.source == CSV_SOURCE {
                    continue;
                }
                let Some(inst) = s.instrument(&id)? else {
                    continue;
                };
                match groups.iter_mut().find(|(src, _)| *src == id.source) {
                    Some((_, v)) => v.push(inst),
                    None => groups.push((id.source.clone(), vec![inst])),
                }
            }
            Ok(groups)
        })
        .await?;

        let mut out = Vec::new();
        for (source, insts) in by_source {
            let Some(provider) = self.provider(&source).provider() else {
                continue;
            };
            for chunk in insts.chunks(QUOTES_CHUNK) {
                match provider.day_changes(chunk).await {
                    Ok(mut changes) => {
                        self.shared.note_ok();
                        out.append(&mut changes);
                    }
                    Err(e) => {
                        self.shared.note_error(&e);
                        return Err(e.into());
                    }
                }
            }
        }
        Ok(out)
    }

    /// [`Engine::search`] with the pairs of the modules that are off too: for a caller
    /// that names a pair, whose cached candles still answer.
    pub fn search_all(&self, query: &str, limit: usize) -> Result<Vec<Instrument>, EngineError> {
        Ok(lock(&self.shared.store).search_instruments(query, limit, &[])?)
    }

    /// Watch channel with the current connection state (status bar, top-bar dot).
    pub fn connection(&self) -> watch::Receiver<ConnectionState> {
        self.shared.connection.subscribe()
    }
}

fn system_now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn charts_work_when_the_indicator_runtime_cannot_start() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open_with_runtime(
            dir.path(),
            modules::Modules::fixed(vec![]),
            Arc::new(|| 0),
            Err("the indicator runtime could not start: injected".into()),
            true,
        )
        .unwrap();
        assert!(engine.indicators_ready());
        assert_eq!(engine.watchlist().unwrap(), vec![]);

        let list = engine.indicators().await;
        assert!(list.indicators.is_empty());
        assert_eq!(
            list.error.as_deref(),
            Some("the indicator runtime could not start: injected")
        );
        let err = engine.install_indicator(vec![]).await.unwrap_err();
        assert!(
            matches!(&err, EngineError::Indicator(m) if m.contains("injected")),
            "{err:?}"
        );
        assert!(engine.chart_indicators().await.is_err());
        assert!(engine.set_chart_indicators(vec![]).await.is_err());
        assert!(engine.remove_indicator("me.x").await.is_err());
    }
}
