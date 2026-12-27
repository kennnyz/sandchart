//! Tauri commands: thin wrappers that parse arguments, call the engine and convert to DTOs.
//! Engine calls that lock SQLite on the calling thread run on the blocking pool.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use sandchart_core::orders::Account;
use sandchart_core::replay::Command;
use sandchart_core::{InstrumentId, Timeframe};
use sandchart_engine::{Engine, EngineError};
use tauri::async_runtime::{JoinHandle, spawn, spawn_blocking};
use tauri::image::Image;
use tauri::ipc::Channel;
use tauri::ipc::{InvokeBody, Request};
use tauri::plugin::PermissionState;
use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_notification::NotificationExt;

use sandchart_indicators::MAX_MODULE_BYTES;

use crate::dto::{
    AgentSessionDto, AlertDto, AlertInputDto, CandlesDto, DataInfoDto, DayChangeDto, DrawingDto,
    DrawingInputDto, FollowStatusDto, IndicatorInfoDto, IndicatorListDto, InspectionDto,
    InstanceDto, InstanceResultDto, InstrumentDto, InstrumentIdDto, LiveDto, MarksDto, ModuleDto,
    PositionInputDto, PositionOutcomeDto, ProblemDto, ReplayStateDto, SettingsDto, connection_name,
    to_agent_session_dtos, to_candles_dto, to_day_change_dto, to_live_dto, to_marks_dto,
    to_replay_state_dto,
};

/// Most results one search returns.
const SEARCH_LIMIT: usize = 50;

/// Most live subscriptions at once; a runaway UI cannot open unbounded Binance streams. The
/// engine keeps the same cap over these and the streams it opens for alerts together.
const MAX_SUBSCRIPTIONS: usize = sandchart_engine::MAX_LIVE_STREAMS;

type Tasks = Arc<Mutex<HashMap<u32, JoinHandle<()>>>>;

/// Running forwarder tasks by subscription id. A task owns its `LiveHandle`, so aborting
/// it drops the handle and stops the provider stream. A task that ends by itself removes
/// its own entry.
#[derive(Default)]
pub struct Subscriptions {
    next_id: AtomicU32,
    tasks: Tasks,
}

impl Subscriptions {
    /// Runs `work` as a subscription and returns its id; errors at the cap.
    fn start(&self, work: impl Future<Output = ()> + Send + 'static) -> Result<u32, String> {
        let mut tasks = lock(&self.tasks);
        if tasks.len() >= MAX_SUBSCRIPTIONS {
            return Err(format!(
                "too many live subscriptions (max {MAX_SUBSCRIPTIONS})"
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let registry = self.tasks.clone();
        // The task cannot reach `remove` before `insert` below: it needs the lock we hold.
        let task = spawn(async move {
            work.await;
            lock(&registry).remove(&id);
        });
        tasks.insert(id, task);
        Ok(id)
    }

    fn stop(&self, id: u32) {
        if let Some(task) = lock(&self.tasks).remove(&id) {
            task.abort();
        }
    }

    pub fn stop_all(&self) {
        for (_, task) in lock(&self.tasks).drain() {
            task.abort();
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        lock(&self.tasks).len()
    }
}

fn lock(tasks: &Tasks) -> std::sync::MutexGuard<'_, HashMap<u32, JoinHandle<()>>> {
    tasks.lock().unwrap_or_else(|p| p.into_inner())
}

pub struct AppState {
    pub engine: Arc<Engine>,
    pub subscriptions: Subscriptions,
    /// Set once the instrument list was synced; the `instruments-synced` event follows.
    pub instruments_ready: Arc<AtomicBool>,
    /// The UI is in Russian: OS notifications follow its language.
    pub russian: Arc<AtomicBool>,
    /// The notification permission was asked for in this run.
    asked_permission: AtomicBool,
    /// The folder the engine was opened on.
    data_dir: PathBuf,
}

impl AppState {
    pub fn new(
        engine: Arc<Engine>,
        instruments_ready: Arc<AtomicBool>,
        russian: Arc<AtomicBool>,
        data_dir: PathBuf,
    ) -> Self {
        Self {
            engine,
            subscriptions: Subscriptions::default(),
            instruments_ready,
            russian,
            asked_permission: AtomicBool::new(false),
            data_dir,
        }
    }
}

/// Every command fails with a `ProblemDto`, so the UI can tell the causes apart.
type CmdResult<T> = Result<T, ProblemDto>;

fn timeframe(code: &str) -> CmdResult<Timeframe> {
    Timeframe::from_code(code)
        .ok_or_else(|| ProblemDto::other(format!("unknown timeframe {code:?}")))
}

/// Runs a sync engine call on the blocking pool.
async fn blocking<T, F>(state: &State<'_, AppState>, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&Engine) -> Result<T, EngineError> + Send + 'static,
{
    let engine = state.engine.clone();
    spawn_blocking(move || f(&engine))
        .await
        .map_err(ProblemDto::other)?
        .map_err(ProblemDto::from)
}

#[tauri::command]
pub async fn search_instruments(
    state: State<'_, AppState>,
    query: String,
) -> CmdResult<Vec<InstrumentDto>> {
    let found = blocking(&state, move |e| e.search(&query, SEARCH_LIMIT)).await?;
    Ok(found.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn get_candles(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
    tf: String,
    before: Option<i64>,
) -> CmdResult<CandlesDto> {
    let id = InstrumentId { source, symbol };
    let page = state
        .engine
        .load_chart(&id, timeframe(&tf)?, before)
        .await?;
    Ok(to_candles_dto(page)?)
}

/// Live events arrive on `on_event`, a channel the UI creates before calling, so none is
/// lost to a listener that registers late.
#[tauri::command]
pub async fn subscribe_live(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
    tf: String,
    on_event: Channel<LiveDto>,
) -> CmdResult<u32> {
    let id = InstrumentId { source, symbol };
    let mut handle = state.engine.subscribe_live(&id, timeframe(&tf)?)?;
    // On the cap error `handle` is dropped here, which stops the stream again.
    let started = state.subscriptions.start(async move {
        while let Some(live) = handle.receiver().recv().await {
            match to_live_dto(live) {
                Ok(dto) => {
                    if on_event.send(dto).is_err() {
                        return; // the page is gone
                    }
                }
                Err(e) => eprintln!("dropping a live event: {e}"),
            }
        }
    });
    started.map_err(ProblemDto::other)
}

#[tauri::command]
pub fn unsubscribe_live(state: State<'_, AppState>, id: u32) {
    state.subscriptions.stop(id);
}

/// Called by the UI on startup: a reloaded page forgets its subscription ids.
#[tauri::command]
pub fn unsubscribe_all(state: State<'_, AppState>) {
    state.subscriptions.stop_all();
}

#[tauri::command]
pub async fn get_watchlist(state: State<'_, AppState>) -> CmdResult<Vec<InstrumentIdDto>> {
    let ids = blocking(&state, |e| e.watchlist()).await?;
    Ok(ids.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn set_watchlist(state: State<'_, AppState>, ids: Vec<InstrumentIdDto>) -> CmdResult<()> {
    let ids: Vec<InstrumentId> = ids.into_iter().map(Into::into).collect();
    blocking(&state, move |e| e.set_watchlist(&ids)).await
}

#[tauri::command]
pub async fn get_watchlist_quotes(state: State<'_, AppState>) -> CmdResult<Vec<DayChangeDto>> {
    let quotes = state.engine.watchlist_quotes().await?;
    Ok(quotes
        .into_iter()
        .map(to_day_change_dto)
        .collect::<Result<_, _>>()?)
}

#[tauri::command]
pub async fn import_csv(
    state: State<'_, AppState>,
    path: String,
    symbol: String,
    tf: String,
) -> CmdResult<InstrumentIdDto> {
    let tf = timeframe(&tf)?;
    let path = PathBuf::from(path);
    let id = blocking(&state, move |e| e.import_csv(&path, &symbol, tf)).await?;
    Ok(id.into())
}

/// True once the first instrument sync succeeded. The UI asks this after it starts
/// listening for `instruments-synced`, so it cannot miss an event sent before.
#[tauri::command]
pub fn get_instruments_ready(state: State<'_, AppState>) -> bool {
    state.instruments_ready.load(Ordering::Acquire)
}

#[tauri::command]
pub fn get_connection(state: State<'_, AppState>) -> &'static str {
    connection_name(*state.engine.connection().borrow())
}

fn check_module_size(bytes: &[u8]) -> CmdResult<()> {
    if bytes.len() > MAX_MODULE_BYTES {
        return Err(ProblemDto::other(format!(
            "the indicator file is {} MiB; the limit is {} MiB",
            bytes.len() / (1024 * 1024),
            MAX_MODULE_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

#[tauri::command]
pub async fn list_indicators(state: State<'_, AppState>) -> CmdResult<IndicatorListDto> {
    Ok(state.engine.indicators().await.into())
}

#[tauri::command]
pub async fn inspect_indicator(
    state: State<'_, AppState>,
    bytes: Vec<u8>,
) -> CmdResult<InspectionDto> {
    check_module_size(&bytes)?;
    Ok(state.engine.inspect_indicator(&bytes).await?.into())
}

#[tauri::command]
pub async fn install_indicator(
    state: State<'_, AppState>,
    bytes: Vec<u8>,
) -> CmdResult<IndicatorInfoDto> {
    check_module_size(&bytes)?;
    Ok(state.engine.install_indicator(bytes).await?.into())
}

#[tauri::command]
pub async fn remove_indicator(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.engine.remove_indicator(&id).await?)
}

#[tauri::command]
pub async fn get_chart_indicators(state: State<'_, AppState>) -> CmdResult<Vec<InstanceDto>> {
    Ok(state
        .engine
        .chart_indicators()
        .await?
        .into_iter()
        .map(Into::into)
        .collect())
}

#[tauri::command]
pub async fn set_chart_indicators(
    state: State<'_, AppState>,
    items: Vec<InstanceDto>,
) -> CmdResult<()> {
    Ok(state
        .engine
        .set_chart_indicators(items.into_iter().map(Into::into).collect())
        .await?)
}

#[tauri::command]
pub async fn compute_indicators(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
    tf: String,
    from_time: i64,
) -> CmdResult<Vec<InstanceResultDto>> {
    let id = InstrumentId { source, symbol };
    let results = state
        .engine
        .compute_indicators(&id, timeframe(&tf)?, from_time)
        .await?;
    Ok(results.into_iter().map(Into::into).collect())
}

#[tauri::command]
pub async fn get_drawings(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
) -> CmdResult<Vec<DrawingDto>> {
    let id = InstrumentId { source, symbol };
    let drawings = state.engine.drawings(&id).await?;
    Ok(drawings.into_iter().map(Into::into).collect())
}

/// Returns the drawing as stored, with the engine's price scale and update time.
#[tauri::command]
pub async fn save_drawing(
    state: State<'_, AppState>,
    drawing: DrawingInputDto,
) -> CmdResult<DrawingDto> {
    Ok(state.engine.save_drawing(drawing.into()).await?.into())
}

#[tauri::command]
pub async fn delete_drawing(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.engine.delete_drawing(&id).await?)
}

/// Saves several drawings in one write, all or none; returns them as stored, in order.
#[tauri::command]
pub async fn save_drawings(
    state: State<'_, AppState>,
    drawings: Vec<DrawingInputDto>,
) -> CmdResult<Vec<DrawingDto>> {
    let list = drawings.into_iter().map(Into::into).collect();
    let saved = state.engine.save_drawings(list).await?;
    Ok(saved.into_iter().map(Into::into).collect())
}

/// Deletes several drawings and their alerts in one write; unknown ids are not an error.
#[tauri::command]
pub async fn delete_drawings(state: State<'_, AppState>, ids: Vec<String>) -> CmdResult<()> {
    Ok(state.engine.delete_drawings(ids).await?)
}

#[tauri::command]
pub async fn get_position_outcomes(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
    tf: String,
    positions: Vec<PositionInputDto>,
) -> CmdResult<Vec<PositionOutcomeDto>> {
    let id = InstrumentId { source, symbol };
    let positions = positions.into_iter().map(|p| (p.id, p.position)).collect();
    let outcomes = state
        .engine
        .position_outcomes(&id, timeframe(&tf)?, positions)
        .await?;
    Ok(outcomes
        .into_iter()
        .map(|(id, outcome)| PositionOutcomeDto { id, outcome })
        .collect())
}

/// Starts a replay stepping `base` at the cached candle opening at `start_time`; the
/// state is of `base`, with every revealed bar.
#[tauri::command]
pub async fn replay_start(
    state: State<'_, AppState>,
    source: String,
    symbol: String,
    base: String,
    start_time: i64,
) -> CmdResult<ReplayStateDto> {
    let id = InstrumentId { source, symbol };
    let st = state
        .engine
        .replay_start(&id, timeframe(&base)?, start_time)
        .await?;
    Ok(to_replay_state_dto(st)?)
}

/// Reveals up to `n` base candles; returns the cut.
#[tauri::command]
pub async fn replay_step(state: State<'_, AppState>, n: u32) -> CmdResult<i64> {
    let cut = state.engine.replay_step(n).await?;
    Ok(crate::dto::safe(cut)?)
}

/// Changes the step resolution to `base`; the state is of `base`, with every revealed bar.
#[tauri::command]
pub async fn replay_set_base(
    state: State<'_, AppState>,
    base: String,
) -> CmdResult<ReplayStateDto> {
    let st = state.engine.replay_set_base(timeframe(&base)?).await?;
    Ok(to_replay_state_dto(st)?)
}

#[tauri::command]
pub async fn replay_command(state: State<'_, AppState>, command: Command) -> CmdResult<()> {
    blocking(&state, move |e| e.replay_command(command)).await
}

/// Sets the session's balance (quote price ticks) and fee (ppm); refused after the first
/// order.
#[tauri::command]
pub async fn replay_set_account(state: State<'_, AppState>, account: Account) -> CmdResult<()> {
    blocking(&state, move |e| e.replay_set_account(account)).await
}

/// The session as a chart of `tf` shows it: the revealed bars from index `cursor` on and
/// the trades from index `trades_from` on.
#[tauri::command]
pub async fn replay_state(
    state: State<'_, AppState>,
    tf: String,
    cursor: u32,
    trades_from: u32,
) -> CmdResult<ReplayStateDto> {
    let tf = timeframe(&tf)?;
    let st = blocking(&state, move |e| e.replay_state(tf, cursor, trades_from)).await?;
    Ok(to_replay_state_dto(st)?)
}

/// What the session's marks leave on the chart at its cut (drawings, notes, indicators), with
/// the version they are at. The UI asks only when `marksVersion` of the state changed. `tf` is
/// the chart's timeframe (any that builds from the base: the view is the same).
#[tauri::command]
pub async fn replay_marks(state: State<'_, AppState>, tf: String) -> CmdResult<MarksDto> {
    let tf = timeframe(&tf)?;
    let st = blocking(&state, move |e| e.replay_state(tf, u32::MAX, u32::MAX)).await?;
    Ok(to_marks_dto(st.marks_version, st.marks)?)
}

/// The indicators the session's marks switched on, over its revealed bars of `tf` from
/// `from_time` on; the instance is the mark's id.
#[tauri::command]
pub async fn replay_mark_indicators(
    state: State<'_, AppState>,
    tf: String,
    from_time: i64,
) -> CmdResult<Vec<InstanceResultDto>> {
    let results = state
        .engine
        .replay_mark_indicators(timeframe(&tf)?, from_time)
        .await?;
    Ok(results.into_iter().map(Into::into).collect())
}

/// Asks where to save the session with the native save panel and writes the file there.
/// Returns the path, or `None` when the user cancelled.
#[tauri::command]
pub async fn replay_save(app: AppHandle, state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let (name, bytes) =
        blocking(&state, |e| Ok((e.replay_file_name()?, e.replay_export()?))).await?;
    spawn_blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .add_filter("Sandchart replay", &["replay"])
            .set_file_name(name)
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let path = with_png_extension(path.into_path().map_err(ProblemDto::other)?);
        std::fs::write(&path, bytes)
            .map_err(|e| ProblemDto::other(format!("cannot write {}: {e}", path.display())))?;
        Ok(Some(path.display().to_string()))
    })
    .await
    .map_err(ProblemDto::other)?
}

/// Opens a `.replay` file sent as the raw request body (no JSON array of 32 MiB numbers).
#[tauri::command]
pub async fn replay_open(
    state: State<'_, AppState>,
    request: Request<'_>,
) -> CmdResult<ReplayStateDto> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(ProblemDto::other(
            "the replay file must be sent as raw bytes",
        ));
    };
    let bytes = bytes.clone();
    let st = blocking(&state, move |e| e.replay_open(&bytes)).await?;
    Ok(to_replay_state_dto(st)?)
}

/// The first bytes of every PNG file.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// A chart image is at most this many bytes: the UI's images are far smaller (16 Mpx, mostly flat colour).
const MAX_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;
/// A chart image has at most this many pixels; the UI caps its images at 16 million, this leaves room for rounding.
const MAX_SNAPSHOT_PIXELS: u64 = 20_000_000;

/// Checks a chart image before it is written or decoded: a PNG within the byte and pixel limits,
/// its size read from the IHDR chunk that follows the signature.
fn check_snapshot(bytes: &[u8]) -> Result<(), ProblemDto> {
    if bytes.len() > MAX_SNAPSHOT_BYTES {
        return Err(ProblemDto::other(format!(
            "the image is {} MiB; the limit is {} MiB",
            bytes.len() / (1024 * 1024),
            MAX_SNAPSHOT_BYTES / (1024 * 1024)
        )));
    }
    if !bytes.starts_with(PNG_SIGNATURE) || bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
        return Err(ProblemDto::other("the image is not a PNG file"));
    }
    let dim = |at: usize| {
        u64::from(u32::from_be_bytes([
            bytes[at],
            bytes[at + 1],
            bytes[at + 2],
            bytes[at + 3],
        ]))
    };
    let (w, h) = (dim(16), dim(20));
    if w * h > MAX_SNAPSHOT_PIXELS {
        return Err(ProblemDto::other(format!(
            "the image is {w} × {h} pixels; the limit is {MAX_SNAPSHOT_PIXELS} pixels"
        )));
    }
    Ok(())
}

/// A file name the save panel can suggest: letters, digits, `.`, `-` and `_` of `raw`, at most
/// 100 of them, ending in `.png`; `chart.png` when nothing is left.
fn snapshot_file_name(raw: &str) -> String {
    let stem: String = raw
        .trim_end_matches(".png")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(96)
        .collect();
    let stem = stem.trim_start_matches('.');
    if stem.is_empty() {
        "chart.png".into()
    } else {
        format!("{stem}.png")
    }
}

/// `path` with `.png` added when the name the user typed has no extension; another extension
/// is the user's choice and stays.
fn with_png_extension(mut path: std::path::PathBuf) -> std::path::PathBuf {
    if path.extension().is_none() {
        path.set_extension("png");
    }
    path
}

/// Saves an image of the chart: a PNG sent as the raw request body, its suggested file name in
/// the `x-file-name` header. Asks where with the native save panel and writes the file there.
/// Returns the path, or `None` when the user cancelled. The web view gets no file system access.
#[tauri::command]
pub async fn snapshot_save(app: AppHandle, request: Request<'_>) -> CmdResult<Option<String>> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(ProblemDto::other("the image must be sent as raw bytes"));
    };
    check_snapshot(bytes)?;
    let name = snapshot_file_name(
        request
            .headers()
            .get("x-file-name")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
    );
    let bytes = bytes.clone();
    spawn_blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .add_filter("PNG image", &["png"])
            .set_file_name(name)
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let path = with_png_extension(path.into_path().map_err(ProblemDto::other)?);
        std::fs::write(&path, bytes)
            .map_err(|e| ProblemDto::other(format!("cannot write {}: {e}", path.display())))?;
        Ok(Some(path.display().to_string()))
    })
    .await
    .map_err(ProblemDto::other)?
}

/// Puts an image of the chart on the clipboard: a PNG sent as the raw request body, decoded to
/// pixels here. The clipboard plugin's JavaScript API stays closed.
#[tauri::command]
pub async fn snapshot_copy(app: AppHandle, request: Request<'_>) -> CmdResult<()> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err(ProblemDto::other("the image must be sent as raw bytes"));
    };
    check_snapshot(bytes)?;
    let bytes = bytes.clone();
    spawn_blocking(move || {
        let image = Image::from_bytes(&bytes).map_err(ProblemDto::other)?;
        app.clipboard()
            .write_image(&image)
            .map_err(ProblemDto::other)
    })
    .await
    .map_err(ProblemDto::other)?
}

#[tauri::command]
pub fn replay_exit(state: State<'_, AppState>) {
    state.engine.replay_exit();
}

/// The agents' replay sessions the app can follow, the active ones first.
#[tauri::command]
pub async fn agent_sessions(state: State<'_, AppState>) -> CmdResult<Vec<AgentSessionDto>> {
    let rows = state.engine.agent_sessions().await?;
    Ok(to_agent_session_dtos(rows)?)
}

/// Follows agent session `id` read-only, replacing any open replay; the state is of its base,
/// with every revealed bar. Changes come as `agent-session` events.
#[tauri::command]
pub async fn replay_follow(state: State<'_, AppState>, id: String) -> CmdResult<ReplayStateDto> {
    let st = state.engine.replay_follow(&id).await?;
    Ok(to_replay_state_dto(st)?)
}

/// Leaves a follow or a review: from watching an agent, the session stays in review at the
/// agent's last cut (paused); from a review, the full session comes back. On the blocking pool:
/// it rebuilds the session's state.
#[tauri::command]
pub async fn replay_unfollow(state: State<'_, AppState>) -> CmdResult<()> {
    blocking(&state, |e| {
        e.replay_unfollow();
        Ok(())
    })
    .await
}

/// Where the shown cut of a followed or reviewed session stands (lag, paused, review, at the
/// start, at the target); `None` when nothing is followed or reviewed.
#[tauri::command]
pub fn replay_follow_status(state: State<'_, AppState>) -> Option<FollowStatusDto> {
    state.engine.replay_follow_status().map(Into::into)
}

/// Pauses or resumes the shown cut of a followed or reviewed session.
#[tauri::command]
pub fn replay_follow_pause(state: State<'_, AppState>, paused: bool) -> CmdResult<()> {
    Ok(state.engine.replay_follow_pause(paused)?)
}

/// Shows the followed or reviewed session at `cut` (a base close time from its start to its
/// target) and pauses it.
#[tauri::command]
pub async fn replay_follow_seek(state: State<'_, AppState>, cut: i64) -> CmdResult<()> {
    blocking(&state, move |e| e.replay_follow_seek(cut)).await
}

/// Moves the shown cut one base bar forward or back and pauses it.
#[tauri::command]
pub async fn replay_follow_step(state: State<'_, AppState>, forward: bool) -> CmdResult<()> {
    blocking(&state, move |e| e.replay_follow_step(forward)).await
}

/// Reviews a session that can no longer move (an opened file at its last bar, a caught-up one,
/// an agent's left by Disconnect) from its start, paused; the state is of its base.
#[tauri::command]
pub async fn replay_review(state: State<'_, AppState>) -> CmdResult<ReplayStateDto> {
    let st = blocking(&state, |e| e.replay_review()).await?;
    Ok(to_replay_state_dto(st)?)
}

/// Bars per second the followed session moves at (1, 2, 5 or 10); `None` jumps to the agent's cut.
#[tauri::command]
pub fn replay_follow_speed(
    state: State<'_, AppState>,
    bars_per_second: Option<u32>,
) -> CmdResult<()> {
    Ok(state.engine.replay_follow_speed(bars_per_second)?)
}

#[tauri::command]
pub async fn get_alerts(state: State<'_, AppState>) -> CmdResult<Vec<AlertDto>> {
    let alerts = state.engine.alerts().await?;
    Ok(alerts.into_iter().map(Into::into).collect())
}

/// Arms an alert (insert or replace by id). The first one asks for the permission to show
/// notifications, not the app's start: most users never set an alert.
#[tauri::command]
pub async fn set_alert(
    app: AppHandle,
    state: State<'_, AppState>,
    alert: AlertInputDto,
) -> CmdResult<AlertDto> {
    let saved = state.engine.set_alert(alert.into()).await?;
    if !state.asked_permission.swap(true, Ordering::AcqRel) {
        let n = app.notification();
        let asked = match n.permission_state() {
            Ok(PermissionState::Granted | PermissionState::Denied) => Ok(()),
            Ok(_) => n.request_permission().map(|_| ()),
            Err(e) => Err(e),
        };
        if let Err(e) = asked {
            eprintln!("cannot ask for the notification permission: {e}");
        }
    }
    Ok(saved.into())
}

#[tauri::command]
pub async fn rearm_alert(state: State<'_, AppState>, id: String) -> CmdResult<AlertDto> {
    Ok(state.engine.rearm_alert(&id).await?.into())
}

#[tauri::command]
pub async fn delete_alert(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    Ok(state.engine.delete_alert(&id).await?)
}

/// Every setting with its value.
#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> CmdResult<SettingsDto> {
    Ok(state.engine.settings().await?.into())
}

/// Stores one setting; the `settings-changed` event follows.
#[tauri::command]
pub async fn set_setting(
    state: State<'_, AppState>,
    key: String,
    value: serde_json::Value,
) -> CmdResult<()> {
    Ok(state.engine.set_setting(&key, value).await?)
}

/// Imports the `localStorage` preferences of 0.7, once; `old` holds them by their old keys.
#[tauri::command]
pub async fn import_legacy_settings(
    state: State<'_, AppState>,
    old: HashMap<String, String>,
) -> CmdResult<SettingsDto> {
    Ok(state.engine.import_legacy_settings(old).await?.into())
}

/// Every module with its hosts, whether it is on and how many candles it has cached.
#[tauri::command]
pub async fn get_modules(state: State<'_, AppState>) -> CmdResult<Vec<ModuleDto>> {
    let modules = state.engine.modules().await?;
    Ok(modules.into_iter().map(Into::into).collect())
}

/// Turns a module on or off at once; the `modules-changed` event follows.
#[tauri::command]
pub async fn set_module_enabled(
    state: State<'_, AppState>,
    id: String,
    enabled: bool,
    consent_rev: Option<u16>,
) -> CmdResult<()> {
    Ok(state
        .engine
        .set_module_enabled_with_consent(&id, enabled, consent_rev)
        .await?)
}

/// Deletes the cached candles of a module that is off; returns how many went.
#[tauri::command]
pub async fn clear_module_data(state: State<'_, AppState>, id: String) -> CmdResult<u64> {
    Ok(state.engine.clear_module_data(&id).await?)
}

/// Where the data is and how large the database file is.
#[tauri::command]
pub async fn get_data_info(state: State<'_, AppState>) -> CmdResult<DataInfoDto> {
    let dir = state.data_dir.clone();
    spawn_blocking(move || {
        let size = |name: &str| std::fs::metadata(dir.join(name)).map_or(0, |m| m.len());
        DataInfoDto {
            db_bytes: size("sandchart.db") + size("sandchart.db-wal"),
            data_dir: dir.to_string_lossy().into_owned(),
        }
    })
    .await
    .map_err(ProblemDto::other)
}

/// The UI's language, for the text of OS notifications (`en` unless `ru`).
#[tauri::command]
pub fn set_language(state: State<'_, AppState>, lang: String) {
    state.russian.store(lang == "ru", Ordering::Release);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn oversized_module_files_are_rejected_early() {
        assert!(check_module_size(&[0; 16]).is_ok());
        let err = check_module_size(&vec![0; MAX_MODULE_BYTES + 1]).unwrap_err();
        assert!(err.message.contains("20 MiB"));
    }

    /// A PNG signature and an IHDR chunk header for `w` × `h`, padded to `len` bytes.
    fn png_head(w: u32, h: u32, len: usize) -> Vec<u8> {
        let mut b = PNG_SIGNATURE.to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.resize(len.max(b.len()), 0);
        b
    }

    #[test]
    fn snapshots_past_the_limits_are_refused() {
        assert!(check_snapshot(&png_head(2880, 1800, 1000)).is_ok());
        let big = check_snapshot(&png_head(100, 100, MAX_SNAPSHOT_BYTES + 1)).unwrap_err();
        assert!(big.message.contains("32 MiB"), "{}", big.message);
        let wide = check_snapshot(&png_head(100_000, 100_000, 1000)).unwrap_err();
        assert!(
            wide.message.contains("100000 × 100000 pixels"),
            "{}",
            wide.message
        );
        assert!(check_snapshot(b"GIF89a").is_err());
        assert!(check_snapshot(PNG_SIGNATURE).is_err());
    }

    #[test]
    fn snapshot_file_names_keep_only_safe_characters() {
        assert_eq!(
            snapshot_file_name("BTCUSDT-1h-2026-12-05-2300.png"),
            "BTCUSDT-1h-2026-12-05-2300.png"
        );
        assert_eq!(snapshot_file_name("../../etc/passwd"), "etcpasswd.png");
        assert_eq!(snapshot_file_name("a/b\\c d.png"), "abcd.png");
        assert_eq!(snapshot_file_name(""), "chart.png");
        assert_eq!(snapshot_file_name("...png"), "chart.png");
        assert_eq!(snapshot_file_name(&"x".repeat(300)).len(), 100);
    }

    #[test]
    fn a_saved_name_without_an_extension_gets_png() {
        let png = |p: &str| with_png_extension(p.into()).display().to_string();
        assert_eq!(png("/tmp/chart"), "/tmp/chart.png");
        assert_eq!(png("/tmp/chart.png"), "/tmp/chart.png");
        assert_eq!(png("/tmp/BTCUSDT-1h.v2"), "/tmp/BTCUSDT-1h.v2");
        assert_eq!(png("/tmp/.hidden"), "/tmp/.hidden.png");
    }

    #[test]
    fn finished_forwarder_removes_its_entry() {
        let subs = Subscriptions::default();
        subs.start(async {}).unwrap();
        for _ in 0..100 {
            if subs.len() == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("entry of a finished subscription was not removed");
    }

    #[test]
    fn rejects_the_33rd_subscription_and_stop_frees_a_slot() {
        let subs = Subscriptions::default();
        let ids: Vec<u32> = (0..MAX_SUBSCRIPTIONS)
            .map(|_| subs.start(std::future::pending()).unwrap())
            .collect();
        assert!(subs.start(std::future::pending()).is_err());
        subs.stop(ids[0]);
        assert!(subs.start(std::future::pending()).is_ok());
        subs.stop_all();
        assert_eq!(subs.len(), 0);
    }
}
