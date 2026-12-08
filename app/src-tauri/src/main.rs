// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod commands;
mod dto;
mod update;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sandchart_data::{ProviderError, modules};
use sandchart_engine::{Engine, EngineError, FollowEvent, SettingsChanged};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast;

use commands::AppState;
use update::UpdaterState;

/// Longest wait between two failed instrument syncs (unless the exchange asks for more).
const MAX_SYNC_DELAY_S: u64 = 60;

/// The sources whose instrument list is being refreshed right now.
type Syncing = Arc<Mutex<HashSet<&'static str>>>;

/// What the background tasks of the instrument lists share.
#[derive(Clone)]
struct Syncs {
    engine: Arc<Engine>,
    ready: Arc<AtomicBool>,
    app: AppHandle,
    running: Syncing,
}

impl Syncs {
    /// Starts a refresh of the instrument list of every source of a module that is on,
    /// unless one of that source still runs. With no such source there is no list to wait
    /// for, and the UI is told at once.
    async fn start(&self) {
        let modules = match self.engine.modules().await {
            Ok(modules) => modules,
            Err(e) => {
                eprintln!("cannot read the modules: {e}");
                return;
            }
        };
        let sources: Vec<&'static str> = modules
            .iter()
            .filter(|m| m.enabled)
            .flat_map(|m| m.def.sources.iter().copied())
            .collect();
        if sources.is_empty() {
            self.done();
        }
        for source in sources {
            let fresh = self
                .running
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(source);
            if fresh {
                tauri::async_runtime::spawn(sync_instruments(self.clone(), source));
            }
        }
    }

    /// Marks the lists ready and tells the UI, which waits for it on a first run (empty
    /// store) to open the default chart.
    fn done(&self) {
        self.ready.store(true, Ordering::Release);
        if let Err(e) = self.app.emit("instruments-synced", ()) {
            eprintln!("cannot emit instruments-synced: {e}");
        }
    }
}

/// Refreshes the instrument list of `source` until it succeeds or its module is turned
/// off, then marks the lists ready.
async fn sync_instruments(syncs: Syncs, source: &'static str) {
    let mut delay_s = 5;
    loop {
        match syncs.engine.sync_instruments(source).await {
            Ok(_) => break,
            // Turning the module on again starts a new refresh.
            Err(EngineError::ModuleOff { .. } | EngineError::UnknownSource(_)) => break,
            Err(e) => {
                eprintln!("instrument sync failed: {e}");
                let wait_s = match e {
                    EngineError::Provider(ProviderError::RateLimited { retry_after_s }) => {
                        retry_after_s
                    }
                    _ => delay_s,
                };
                delay_s = (delay_s * 2).min(MAX_SYNC_DELAY_S);
                tokio::time::sleep(Duration::from_secs(wait_s)).await;
            }
        }
    }
    syncs
        .running
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(source);
    syncs.done();
}

/// Tells the UI as `modules-changed` when a module was switched or cleared, and refreshes
/// the instrument lists of the modules that are on, until the engine goes away.
async fn forward_modules(syncs: Syncs) {
    let mut events = syncs.engine.module_events();
    loop {
        match events.recv().await {
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
        if let Err(e) = syncs.app.emit("modules-changed", ()) {
            eprintln!("cannot emit modules-changed: {e}");
        }
        syncs.start().await;
    }
}

/// Forwards the follow loop's events as `agent-session` until the engine goes away.
async fn forward_follow(mut events: broadcast::Receiver<FollowEvent>, app: AppHandle) {
    loop {
        let event = match events.recv().await {
            Ok(e) => e,
            // Missed events: the UI reads the state again, which is where the session stands.
            Err(broadcast::error::RecvError::Lagged(_)) => FollowEvent::Changed,
            Err(broadcast::error::RecvError::Closed) => return,
        };
        if let Err(e) = app.emit("agent-session", dto::AgentSessionEventDto::from(event)) {
            eprintln!("cannot emit agent-session: {e}");
        }
    }
}

/// Forwards changed settings as `settings-changed` until the engine goes away.
async fn forward_settings(engine: Arc<Engine>, app: AppHandle) {
    let mut events = engine.settings_events();
    loop {
        let changed = match events.recv().await {
            Ok(e) => e,
            // Missed events: send every setting, which covers whatever changed.
            Err(broadcast::error::RecvError::Lagged(_)) => match engine.settings().await {
                Ok(all) => SettingsChanged(
                    all.values
                        .into_iter()
                        .map(|(key, value)| (key.to_owned(), value))
                        .collect(),
                ),
                Err(e) => {
                    eprintln!("cannot read the settings: {e}");
                    continue;
                }
            },
            Err(broadcast::error::RecvError::Closed) => return,
        };
        if let Err(e) = app.emit("settings-changed", dto::to_settings_changed(changed)) {
            eprintln!("cannot emit settings-changed: {e}");
        }
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(UpdaterState::default())
        .setup(|app| {
            let dirs = directories::ProjectDirs::from("", "", "Sandchart")
                .ok_or("cannot find the OS data directory")?;
            std::fs::create_dir_all(dirs.data_dir())?;
            let engine = Arc::new(Engine::open_modules(
                dirs.data_dir(),
                Some(&dirs.cache_dir().join("indicators")),
                modules::REGISTRY,
                Arc::new(modules::providers),
            )?);

            // Refresh the instrument lists in the background; the cached ones serve
            // meanwhile. A module turned on later gets its refresh then.
            let ready = Arc::new(AtomicBool::new(false));
            let syncs = Syncs {
                engine: engine.clone(),
                ready: ready.clone(),
                app: app.handle().clone(),
                running: Syncing::default(),
            };
            let first = syncs.clone();
            tauri::async_runtime::spawn(async move { first.start().await });
            tauri::async_runtime::spawn(forward_modules(syncs));
            // A second copy of the app may switch a module: follow it.
            let follower = engine.clone();
            tauri::async_runtime::spawn(async move { follower.run_modules().await });

            // Forward connection state changes to the UI.
            let mut connection = engine.connection();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while connection.changed().await.is_ok() {
                    let name = dto::connection_name(*connection.borrow_and_update());
                    if let Err(e) = handle.emit("connection", name) {
                        eprintln!("cannot emit connection: {e}");
                    }
                }
            });

            // Alerts: arm the stored ones, keep their streams, report what fires.
            let russian = Arc::new(AtomicBool::new(false));
            let service = engine.clone();
            tauri::async_runtime::spawn(async move { service.run_alerts().await });
            tauri::async_runtime::spawn(alerts::forward(
                engine.alert_events(),
                engine.clone(),
                app.handle().clone(),
                russian.clone(),
            ));

            // Agent sessions: the follow loop paces a followed session; its events go to the UI.
            let follower = engine.clone();
            tauri::async_runtime::spawn(async move { follower.run_follow().await });
            tauri::async_runtime::spawn(forward_follow(
                engine.follow_events(),
                app.handle().clone(),
            ));

            tauri::async_runtime::spawn(forward_settings(engine.clone(), app.handle().clone()));

            app.manage(AppState::new(
                engine,
                ready,
                russian,
                dirs.data_dir().to_path_buf(),
            ));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window stops every live stream.
            if let tauri::WindowEvent::Destroyed = event
                && let Some(state) = window.try_state::<AppState>()
            {
                state.subscriptions.stop_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::search_instruments,
            commands::get_candles,
            commands::subscribe_live,
            commands::unsubscribe_live,
            commands::unsubscribe_all,
            commands::get_watchlist,
            commands::set_watchlist,
            commands::get_watchlist_quotes,
            commands::import_csv,
            commands::get_connection,
            commands::get_instruments_ready,
            commands::list_indicators,
            commands::inspect_indicator,
            commands::install_indicator,
            commands::remove_indicator,
            commands::get_chart_indicators,
            commands::set_chart_indicators,
            commands::compute_indicators,
            commands::get_drawings,
            commands::save_drawing,
            commands::delete_drawing,
            commands::save_drawings,
            commands::delete_drawings,
            commands::get_position_outcomes,
            commands::replay_start,
            commands::replay_step,
            commands::replay_set_base,
            commands::replay_command,
            commands::replay_set_account,
            commands::replay_state,
            commands::replay_save,
            commands::replay_open,
            commands::replay_exit,
            commands::snapshot_save,
            commands::snapshot_copy,
            commands::replay_marks,
            commands::replay_mark_indicators,
            commands::agent_sessions,
            commands::replay_follow,
            commands::replay_unfollow,
            commands::replay_follow_speed,
            commands::replay_follow_status,
            commands::replay_follow_pause,
            commands::replay_follow_seek,
            commands::replay_follow_step,
            commands::replay_review,
            commands::get_alerts,
            commands::set_alert,
            commands::rearm_alert,
            commands::delete_alert,
            commands::set_language,
            commands::get_settings,
            commands::set_setting,
            commands::import_legacy_settings,
            commands::get_modules,
            commands::set_module_enabled,
            commands::clear_module_data,
            commands::get_data_info,
            update::check_update,
            update::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Sandchart");
}
