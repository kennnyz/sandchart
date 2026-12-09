//! The replay session (ADR 0005, ADR 0008): one at a time, over base candles held in
//! memory. The session steps its base timeframe; the cut is the close time of the last
//! revealed base candle. Charts of any timeframe that builds from the base are aggregated
//! from the revealed base candles, so nothing after the cut ever leaves the engine.
//!
//! A session started from the cache reads newer candles when its steps reach the last
//! loaded one (the store, else the provider). When none is left it has caught up with real
//! time and its backtest ends there: it takes no more steps or commands, the trade still
//! open is unfinished, and it stops holding the pair's live updates back, so the chart shows
//! live data again while the session stays at its cut.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, MutexGuard, PoisonError};

use crate::alerts::drawing_body;
use crate::chart::fetch_window;
use crate::{Engine, EngineError, PAGE, Shared, blocking, lock};
use sandchart_core::agent::Anon;
use sandchart_core::aggregate::aggregate;
use sandchart_core::alert::{Watch, zone_touch};
use sandchart_core::drawing::{Anchor, DrawingBody};
use sandchart_core::marks::{self, MarkBody, MarksView, Shape, ViewIndicator};
use sandchart_core::orders::{Account, Cancelled, OrderSide, PendingOrder, PositionView};
use sandchart_core::replay::{
    Command, DEFAULT_FEE_PPM, ExitReason, MAX_CANDLES, ReplayFile, Simulation, Stats, Trade,
    candle_hash, check_candles, legacy_account, revealed, simulate,
};
use sandchart_core::{Candle, Instrument, InstrumentId, JS_SAFE_MAX, Timeframe, format_scaled};
use sandchart_data::Provider;
use sandchart_indicators::{MarkerShape, ParamValue, SeriesData};
use sandchart_store::AgentSessionRow;

/// Base candles shown before the start, for context.
pub const REPLAY_CONTEXT: usize = 500;
/// Most base candles of context a re-base to a lower timeframe loads before the start
/// (ADR 0008): the old context's time span when it fits, else its newest part.
pub const REBASE_CONTEXT: usize = 5_000;
/// Base candles a re-base to a lower timeframe loads past the cut; steps load the rest.
const AHEAD: usize = PAGE as usize;
/// Most newer base candles one load reads, so a step never waits for a long window.
const NEWER_BATCH: usize = 3 * PAGE as usize;

const DAY_MS: i64 = 86_400_000;

pub(crate) struct Session {
    /// Unique per session and per re-base in this process, so indicator results computed
    /// over other candles never mix.
    id: u64,
    instrument: Instrument,
    /// The step resolution: the timeframe of `candles`.
    base: Timeframe,
    /// Closed base candles: context, the revealed ones up to the cut, maybe later ones.
    /// Shared, so readers take it out of the lock (`replay_bars`) instead of working under it.
    candles: Arc<Vec<Candle>>,
    /// The cut when the replay began.
    start: i64,
    /// The close time of the last revealed base candle.
    cut: i64,
    commands: Vec<Command>,
    /// The session's balance and fee, fixed once the first order is given.
    account: Account,
    /// The simulation of `commands` up to the cut, until a step or a command changes it.
    sim: Option<Simulation>,
    /// Started from the cache of a pair with a provider: it reads newer candles and can
    /// catch up. A file's session (or a CSV pair's) ends at its last candle.
    live: bool,
    /// The cut at which the session caught up with real time and its backtest ended (for
    /// a file, the one it was saved with). The cut never moves past it.
    caught_up_at: Option<i64>,
    /// Why the last load of newer candles failed; the next step tries again.
    newer_error: Option<String>,
    /// Bumped by every change a re-base must not overwrite: a step, a command, newer
    /// candles, catching up. A re-base swaps its candles in only if it is unchanged.
    version: u64,
    /// The revealed candles aggregated to one timeframe above the base, at `version`: a step
    /// aggregates once for its state, the indicators and the position outcomes.
    view: Option<View>,
    /// Per timeframe above the base, the cached exchange candles that close before the
    /// aggregated ones begin and by the start ([`Engine::replay_state`] reads them once per
    /// session id): history to look at, all of it before the start, so nothing after the cut.
    prefix: HashMap<Timeframe, Arc<Vec<Candle>>>,
    /// The target this session shows read-only: the agent's session it follows (ADR 0009,
    /// decision 6) or, in a review, its own full state. Its own cut is the shown one, which
    /// moves toward the target's; it holds the target's commands and marks up to it.
    follows: Option<Follow>,
    /// Drawings, notes and indicators made on the session, each at the cut it was made at
    /// ([`marks`]). A followed session holds the agent's marks up to its shown cut.
    marks: Vec<marks::Mark>,
    /// [`marks::view`] of `marks` at the cut, for the session `id` and `version` it was made at.
    marks_view: Option<MarksCache>,
    /// An agent's session left by Disconnect: the owner never steps, trades, marks or
    /// re-bases it, so an agent's trades and the owner's never mix.
    agent: bool,
}

/// The target a watched session's shown cut moves toward: the agent's last confirmed row,
/// or for a review the session's own full state. Its cut, commands and marks are confirmed:
/// the shown cut is never set past `cut`.
pub(crate) struct Follow {
    cut: i64,
    commands: Vec<Command>,
    /// All made at or before `cut`.
    marks: Vec<marks::Mark>,
    caught_up_at: Option<i64>,
    source: Source,
    /// The shown cut stays where it is until resumed; a row is still read.
    paused: bool,
    /// Bumped by every pause, resume, seek and step, so the follow loop drops its beat and
    /// any hold on a note.
    control: u64,
}

/// Where a watched session's target comes from.
pub(crate) enum Source {
    /// The agent's row `id`, read while it changes.
    Row {
        id: String,
        active: bool,
        /// The `updated_at` of the last row read, whether it matched or not.
        updated_at: i64,
    },
    /// A review: the target is the session's own full state when the review began.
    Review,
}

impl Follow {
    fn of(row: AgentSessionRow) -> Follow {
        Follow {
            cut: row.cut,
            commands: row.commands,
            marks: row.marks,
            caught_up_at: row.caught_up_at,
            source: Source::Row {
                id: row.id,
                active: row.active,
                updated_at: row.updated_at,
            },
            paused: false,
            control: 0,
        }
    }

    /// The session behind the target has ended: the agent's, or a review's (always).
    fn ended(&self) -> bool {
        match &self.source {
            Source::Row { active, .. } => !active,
            Source::Review => true,
        }
    }
}

/// Where a watched session stands, read by the follow loop.
pub(crate) struct LoopStatus {
    /// The row to read and the `updated_at` last read; `None` for a review.
    pub row: Option<(String, i64)>,
    pub ended: bool,
    /// The shown cut is not the target's yet.
    pub behind: bool,
    pub paused: bool,
    pub control: u64,
}

/// Where the shown cut of a followed or reviewed session stands, for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FollowStatus {
    /// Base bars from the shown cut to the target's cut.
    pub behind: u32,
    pub paused: bool,
    /// A review: no agent behind it, its target is the session's own full state.
    pub reviewing: bool,
    /// The shown cut is the session's start.
    pub at_start: bool,
    /// The shown cut is the target's cut.
    pub at_target: bool,
}

/// The marks view of one session version and the number it is shown with.
struct MarksCache {
    id: u64,
    version: u64,
    view: MarksView,
    /// [`ReplayState::marks_version`] of `view`.
    number: u64,
}

/// A 64-bit hash of the view's JSON: equal views have equal numbers in any session.
fn marks_number(view: &MarksView) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    serde_json::to_string(view)
        .expect("a marks view is plain data")
        .hash(&mut h);
    h.finish()
}

struct View {
    version: u64,
    tf: Timeframe,
    bars: Arc<Vec<Candle>>,
}

/// What the UI gets for one chart timeframe `tf` (the base or one that builds from it):
/// the revealed bars of `tf` from index `from` on, never one with data after the cut, and
/// the trades from `trades_from` on (closed trades never change, so the UI keeps those it
/// has; the open trade, always the last, always comes).
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayState {
    pub instrument: Instrument,
    /// The step resolution.
    pub base: Timeframe,
    /// The timeframe of `bars`.
    pub tf: Timeframe,
    /// Index of the `tf` bar that holds the first replayed base candle.
    pub start: u32,
    /// Index of the last revealed `tf` bar.
    pub current: u32,
    /// The close time of the last revealed base candle. Commands carry it as their time.
    pub cut: i64,
    /// No base candle is left to reveal, and no newer one can be loaded (a file's end, a
    /// pair without a provider, the candle limit, or caught up).
    pub at_end: bool,
    /// The replay reached the newest data in this session: the pair's live data flows
    /// again (for display), and no step and no command is taken.
    pub caught_up: bool,
    /// The cut at which the backtest ended at real time (also for a file saved after
    /// catching up); the trade still open there is unfinished.
    pub caught_up_at: Option<i64>,
    /// The last `tf` bar is still forming: more base candles go into it.
    pub partial: bool,
    /// Why newer candles could not be loaded at the last step (a notice: the step itself
    /// happened, and the next one tries again); `None` once a load worked.
    pub newer_error: Option<String>,
    /// Index of `bars[0]`.
    pub from: u32,
    pub bars: Vec<Candle>,
    /// Index of `trades[0]` among all the trades.
    pub trades_from: u32,
    pub trades: Vec<Trade>,
    pub stats: Stats,
    /// The session's balance and fee.
    pub account: Account,
    /// The balance and fee can no longer change: an order or a legacy open was given
    /// (the rule of [`Engine::replay_set_account`]).
    pub account_locked: bool,
    /// The open position at the cut, marked to its close.
    pub position: Option<PositionView>,
    /// Pending orders.
    pub orders: Vec<PendingOrder>,
    /// Orders the session cancelled by itself.
    pub cancelled: Vec<Cancelled>,
    /// Free funds for an order that opens or adds, in quote price ticks.
    pub free: i64,
    /// What the session's marks leave on the chart at the cut.
    pub marks: MarksView,
    /// A hash of `marks`: it changes when they do (not on every step), barring a 64-bit
    /// collision, and is the same for the same marks in any session, so a caller can send
    /// `marks` on only when this differs from the last one it sent.
    pub marks_version: u64,
}

/// Most base bars one [`Engine::replay_step_until`] reveals.
pub const MAX_STEP_UNTIL: u32 = 5_000;

/// What [`Engine::replay_step_until`] looks for on each newly revealed base bar (ADR 0009,
/// decision 7).
#[derive(Debug, Clone, PartialEq)]
pub enum Until {
    /// A marker of `module` on the newly revealed base bar; `shapes` empty means any. With
    /// `anon` the module runs on the bars of that anonymized session, as
    /// [`Engine::replay_indicator`] runs it for the agent's status.
    Marker {
        module: String,
        params: Vec<(String, ParamValue)>,
        shapes: Vec<MarkerShape>,
        anon: Option<Anon>,
    },
    /// The price reaches drawing `drawing` on the new bar: an owner's `hline`, `hray`,
    /// `trend` or `channel` (either edge) drawing of the pair, or one of the session's own level, trend or zone drawings
    /// ([`marks`]). A session drawing's id is `d<n>`; an id that names an active one wins
    /// over an owner drawing (owner ids are UUID-like, so they do not clash in practice).
    Touch { drawing: String },
}

/// Why [`Engine::replay_step_until`] stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stopped {
    /// The condition holds on the last revealed bar.
    Candidate,
    /// The trade open before the last revealed bar exited on it (its stop or its take).
    TradeClosed,
    /// `max_bars` bars were revealed.
    MaxBars,
    /// The replay caught up with real time: its backtest is finished.
    CaughtUp,
    /// No bar is left to reveal now: the session's last candle (a file, a pair without a
    /// provider, the candle limit), or newer candles could not be loaded (the state's
    /// `newer_error` says why, and the next step tries again).
    AtEnd,
}

/// The result of [`Engine::replay_step_until`].
#[derive(Debug, Clone, PartialEq)]
pub struct StepOutcome {
    /// The cut after the step.
    pub cut: i64,
    /// How many base bars the step revealed.
    pub bars: u32,
    pub stopped: Stopped,
    /// What held on the last revealed bar, with [`Stopped::Candidate`] only: taken from the
    /// check that decided the stop.
    pub candidate: Option<Candidate>,
}

/// What made a step stop at a candidate bar, opening at `open_time`.
#[derive(Debug, Clone, PartialEq)]
pub enum Candidate {
    /// Every marker of the module on the bar, in the module's order (also those of shapes
    /// the step did not ask for).
    Markers { open_time: i64, marks: Vec<Mark> },
    /// The level of `drawing` at the bar's open time, in ticks.
    Touch {
        open_time: i64,
        drawing: String,
        level: i64,
    },
}

/// One marker on a candidate bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub shape: MarkerShape,
    pub text: Option<String>,
}

/// An [`Until`] resolved before the first step.
enum Check {
    Plain,
    Marker {
        module: String,
        params: Vec<(String, ParamValue)>,
        shapes: Vec<MarkerShape>,
        anon: Option<Anon>,
    },
    Touch {
        drawing: String,
        target: Target,
    },
}

/// What a touch step watches.
enum Target {
    /// A level, a line or the edges of a channel ([`Watch::touch`]).
    Line(Watch),
    /// A zone of the session ([`zone_touch`]).
    Zone {
        a: Anchor,
        b: Anchor,
        extend_right: bool,
    },
}

/// The session after one step of [`Engine::replay_step_until`], read under the lock.
struct Stepped {
    cut: i64,
    caught_up: bool,
    /// A bar is left to reveal, or newer ones may still load.
    left: bool,
    /// The reason of the last trade, when the trade was open before the step.
    reason: Option<ExitReason>,
    /// The last revealed base candle and the close of the one before it.
    bar: Candle,
    prev_close: Option<i64>,
}

fn changed_while_marking() -> EngineError {
    EngineError::Replay("the replay changed while the mark was checked; mark it again".into())
}

fn changed_while_stepping() -> EngineError {
    EngineError::Replay("the replay changed while it stepped; step again".into())
}

/// A snapshot of the open replay's revealed bars of one timeframe, taken by
/// [`crate::Shared::replay_bars`].
pub(crate) struct ReplayBars {
    pub instrument: Instrument,
    pub session: u64,
    /// The snapshot's content is fixed by `(session, cut)`.
    pub cut: i64,
    base: Timeframe,
    tf: Timeframe,
    candles: Arc<Vec<Candle>>,
    /// How many base candles are revealed.
    len: usize,
    /// The session's aggregated bars of `tf`, when it had them at this cut.
    view: Option<Arc<Vec<Candle>>>,
    /// The session's cached candles of `tf` before the aggregated ones; `view` has them.
    prefix: Option<Arc<Vec<Candle>>>,
}

impl ReplayBars {
    /// The revealed bars of the snapshot's timeframe; aggregation (when the session had
    /// none ready) runs here, off the lock.
    pub fn revealed(&self) -> Result<Cow<'_, [Candle]>, EngineError> {
        match &self.view {
            Some(bars) => Ok(Cow::Borrowed(bars.as_slice())),
            None => {
                let bars = bars_of(&self.candles[..self.len], self.base, self.tf)?;
                Ok(match self.prefix.as_deref() {
                    Some(p) if !p.is_empty() => Cow::Owned(joined(p, &bars)),
                    _ => bars,
                })
            }
        }
    }

    /// How many bars before the aggregated ones come from the cache; with `session` and
    /// `cut` it fixes the snapshot's content.
    pub fn prefix_len(&self) -> usize {
        self.prefix.as_ref().map_or(0, |p| p.len())
    }
}

/// `prefix` followed by `bars`.
fn joined(prefix: &[Candle], bars: &[Candle]) -> Vec<Candle> {
    let mut out = Vec::with_capacity(prefix.len() + bars.len());
    out.extend_from_slice(prefix);
    out.extend_from_slice(bars);
    out
}

/// `tf` bars from revealed base candles; `tf` was checked with [`check_view`]. Fails only
/// for a summed volume the UI cannot hold.
fn bars_of(
    shown: &[Candle],
    base: Timeframe,
    tf: Timeframe,
) -> Result<Cow<'_, [Candle]>, EngineError> {
    Ok(if tf == base {
        Cow::Borrowed(shown)
    } else {
        Cow::Owned(aggregate(shown, base, tf).map_err(EngineError::Replay)?)
    })
}

/// Whether a replay stepping `base` can show `tf`.
fn check_view(base: Timeframe, tf: Timeframe) -> Result<(), EngineError> {
    if tf.builds_from(base) {
        return Ok(());
    }
    let (b, t) = (base.code(), tf.code());
    Err(EngineError::Replay(if base.builds_from(tf) {
        format!(
            "the replay steps {b} candles, so {t} candles cannot be built from them; re-base it to {t} first"
        )
    } else {
        format!("{t} candles cannot be built from {b} candles")
    }))
}

/// Every number of `st` fits a JavaScript number exactly (±(2^53 - 1)), as the IPC layer
/// requires; [`check_candles`] already bounds a file's candles and close times.
fn js_safe(st: &ReplayState) -> Result<(), EngineError> {
    let bars = st
        .bars
        .iter()
        .flat_map(|c| [c.open_time, c.open, c.high, c.low, c.close, c.volume]);
    let trades = st.trades.iter().flat_map(|t| {
        [
            t.entry_time,
            t.entry_fill_time,
            t.entry_price,
            t.initial_stop,
            t.stop,
        ]
        .into_iter()
        .chain(t.take)
        .chain(t.exit_time)
        .chain(t.exit_fill_time)
        .chain(t.exit_price)
    });
    let position = st.position.iter().flat_map(|p| {
        [p.qty, p.avg_entry, p.stop, p.risk, p.unrealized]
            .into_iter()
            .chain(p.take)
    });
    let orders = st.orders.iter().flat_map(|o| {
        [o.qty, o.price, o.placed]
            .into_iter()
            .chain(o.stop)
            .chain(o.take)
    });
    let cancelled = st.cancelled.iter().map(|c| c.time);
    let mut all = [st.cut, st.account.balance, st.free]
        .into_iter()
        .chain(st.caught_up_at)
        .chain(bars)
        .chain(trades)
        .chain(position)
        .chain(orders)
        .chain(cancelled);
    match all.find(|v| v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs()) {
        Some(v) => Err(EngineError::Replay(format!(
            "the replay holds {v}, outside ±(2^53 - 1)"
        ))),
        None => Ok(()),
    }
}

fn next_session_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn no_session() -> EngineError {
    EngineError::Replay("no replay is open".into())
}

fn reviewing_error() -> EngineError {
    EngineError::Replay("this replay is being reviewed; leave the review to use it yourself".into())
}

fn not_watched() -> EngineError {
    EngineError::Replay("this replay is not being watched".into())
}

fn following_error() -> EngineError {
    EngineError::Replay(
        "this replay follows an agent's session; disconnect to use it yourself".into(),
    )
}

fn follow_failed() -> EngineError {
    EngineError::Replay(
        "cannot show the agent's session: its candles differ from this cache".into(),
    )
}

fn marks_failed() -> EngineError {
    EngineError::Replay("cannot show the agent's session: its marks do not fit its candles".into())
}

/// Whether `marks` fit the agent's session over `candles` ([`marks::check_all`]); checked off
/// the async threads.
async fn marks_fit(
    marks: Vec<marks::Mark>,
    base: Timeframe,
    candles: Arc<Vec<Candle>>,
    start: i64,
    cut: i64,
) -> Result<bool, EngineError> {
    crate::spawn_blocking(move || Ok(marks::check_all(&marks, base, &candles, start, cut).is_ok()))
        .await
}

/// Whether the agent's span of `candles` (see [`Session::agent_span`]) from `start` to `cut`
/// is the one `hash` was made of; hashed off the async threads.
async fn same_candles(
    base: Timeframe,
    candles: Arc<Vec<Candle>>,
    start: i64,
    cut: i64,
    hash: String,
) -> Result<bool, EngineError> {
    crate::spawn_blocking(move || {
        Ok(candle_hash(Session::agent_span(base, &candles, start, cut)) == hash)
    })
    .await
}

fn caught_up_error(what: &str) -> EngineError {
    EngineError::Replay(format!(
        "the replay has caught up with real time, so its backtest is finished: it takes no {what}"
    ))
}

/// Keeps the leading candles of `candles` that are closed at `now`.
fn closed_by(candles: &mut Vec<Candle>, tf: Timeframe, now: i64) {
    let n = candles.partition_point(|c| tf.close_time(c.open_time) <= now);
    candles.truncate(n);
}

impl Session {
    /// The base candles an agent session's `candle_hash` is made of, by the writer and by a
    /// follower alike: from the one that closes at `start` through `cut`. The context before
    /// the start is left out, so a cache with more or less history before it still matches.
    pub(crate) fn agent_span(
        base: Timeframe,
        candles: &[Candle],
        start: i64,
        cut: i64,
    ) -> &[Candle] {
        let first = revealed(base, candles, start).len().saturating_sub(1);
        &revealed(base, candles, cut)[first..]
    }

    fn revealed_len(&self) -> usize {
        revealed(self.base, &self.candles, self.cut).len()
    }

    fn simulate(&self, commands: &[Command]) -> Result<Simulation, EngineError> {
        let sim = simulate(
            self.base,
            &self.candles,
            self.start,
            self.cut,
            scales(&self.instrument),
            self.account,
            commands,
        )
        .map_err(EngineError::Replay)?;
        Ok(if self.caught_up_at.is_some() {
            sim.at_real_time()
        } else {
            sim
        })
    }

    /// Caught up with real time in this run: the pair's live data is no longer held back.
    fn caught_up(&self) -> bool {
        self.live && self.caught_up_at.is_some()
    }

    /// Every loaded candle is revealed and newer ones may still be loaded.
    fn wants_more(&self) -> bool {
        self.live
            && self.caught_up_at.is_none()
            && self.candles.len() < MAX_CANDLES
            && self.revealed_len() == self.candles.len()
    }

    /// The revealed candles aggregated to `tf` (above the base), once per `version`.
    fn aggregated(&mut self, tf: Timeframe) -> Result<Arc<Vec<Candle>>, EngineError> {
        if let Some(v) = self.ready(tf) {
            return Ok(v);
        }
        let shown = revealed(self.base, &self.candles, self.cut);
        let agg = aggregate(shown, self.base, tf).map_err(EngineError::Replay)?;
        let bars = Arc::new(match self.prefix.get(&tf) {
            Some(p) if !p.is_empty() => joined(p, &agg),
            _ => agg,
        });
        self.view = Some(View {
            version: self.version,
            tf,
            bars: Arc::clone(&bars),
        });
        Ok(bars)
    }

    /// What [`Engine::replay_state`] reads for `tf` when the session has no prefix of it yet:
    /// the session id, the pair, and the time the cached candles must close by. That is the
    /// open of the first bucket the base candles cover in full (the aggregated bars begin
    /// there), or the start if it is earlier.
    fn prefix_needed(&self, tf: Timeframe) -> Option<(u64, InstrumentId, i64)> {
        if tf == self.base || !tf.builds_from(self.base) || self.prefix.contains_key(&tf) {
            return None;
        }
        let first = self.candles.first()?.open_time;
        let full = if tf.bucket_start(first) == first {
            first
        } else {
            tf.bucket_end(first)
        };
        Some((self.id, self.instrument.id.clone(), full.min(self.start)))
    }

    /// Keeps `bars` as the prefix of `tf`; the view of `tf` is built again with it.
    fn set_prefix(&mut self, tf: Timeframe, bars: Vec<Candle>) {
        self.prefix.insert(tf, Arc::new(bars));
        if self.view.as_ref().is_some_and(|v| v.tf == tf) {
            self.view = None;
        }
    }

    /// The aggregated bars of `tf`, if they are ready for this `version`.
    fn ready(&self, tf: Timeframe) -> Option<Arc<Vec<Candle>>> {
        self.view
            .as_ref()
            .filter(|v| v.version == self.version && v.tf == tf)
            .map(|v| Arc::clone(&v.bars))
    }

    /// [`marks::view`] at the cut and its number, computed once per change of the session;
    /// the number changes only when the view does.
    fn marks_view(&mut self) -> (MarksView, u64) {
        let (id, version) = (self.id, self.version);
        match &mut self.marks_view {
            Some(c) if (c.id, c.version) == (id, version) => {}
            Some(c) if c.id == id => {
                let view = marks::view(&self.marks, self.cut);
                if view != c.view {
                    c.number = marks_number(&view);
                    c.view = view;
                }
                c.version = version;
            }
            _ => {
                let view = marks::view(&self.marks, self.cut);
                self.marks_view = Some(MarksCache {
                    id,
                    version,
                    number: marks_number(&view),
                    view,
                });
            }
        }
        let c = self.marks_view.as_ref().expect("set above");
        (c.view.clone(), c.number)
    }

    fn state(
        &mut self,
        tf: Timeframe,
        cursor: u32,
        trades_from: u32,
    ) -> Result<ReplayState, EngineError> {
        check_view(self.base, tf)?;
        let view = (tf != self.base).then(|| self.aggregated(tf)).transpose()?;
        let sim = match self.sim.take() {
            Some(sim) => sim,
            None => self.simulate(&self.commands)?,
        };
        let (marks, marks_version) = self.marks_view();
        let shown = revealed(self.base, &self.candles, self.cut);
        let bars: &[Candle] = view.as_deref().map_or(shown, Vec::as_slice);
        // The base candle that closes at the start (the session simulated, so it exists).
        let first = revealed(self.base, &self.candles, self.start)
            .last()
            .map_or(i64::MIN, |c| c.open_time);
        let key = if tf == self.base {
            first
        } else {
            tf.bucket_start(first)
        };
        let start = bars
            .partition_point(|b| b.open_time <= key)
            .saturating_sub(1);
        let partial = tf != self.base
            && bars
                .last()
                .is_some_and(|b| tf.bucket_end(b.open_time) > self.cut);
        let from = (cursor as usize).min(bars.len());
        let open = sim
            .trades
            .last()
            .is_some_and(|t| t.reason == ExitReason::Open);
        let closed = sim.trades.len() - usize::from(open);
        let tfrom = (trades_from as usize).min(closed);
        let st = ReplayState {
            instrument: self.instrument.clone(),
            base: self.base,
            tf,
            start: start as u32,
            current: bars.len().saturating_sub(1) as u32,
            cut: self.cut,
            // A followed session ends where the agent's does, whatever candles it holds.
            at_end: match &self.follows {
                Some(f) => self.cut == f.cut && (f.caught_up_at.is_some() || f.ended()),
                None => shown.len() == self.candles.len() && !self.wants_more(),
            },
            caught_up: self.caught_up(),
            caught_up_at: self.caught_up_at,
            partial,
            newer_error: self.newer_error.clone(),
            from: from as u32,
            bars: bars[from..].to_vec(),
            trades_from: tfrom as u32,
            trades: sim.trades[tfrom..].to_vec(),
            stats: sim.stats,
            account: self.account,
            account_locked: self.account_locked(),
            position: sim.position,
            orders: sim.orders.clone(),
            cancelled: sim.cancelled.clone(),
            free: sim.free,
            marks,
            marks_version,
        };
        self.sim = Some(sim);
        Ok(st)
    }

    /// An order or a legacy open exists: a new balance would make it bigger than its funds.
    fn account_locked(&self) -> bool {
        self.commands
            .iter()
            .any(|c| matches!(c, Command::Order { .. } | Command::Open { .. }))
    }

    /// The exit reason of the last trade at the cut, simulating when a change cleared it.
    fn last_reason(&mut self) -> Result<Option<ExitReason>, EngineError> {
        Ok(self.current()?.trades.last().map(|t| t.reason))
    }

    /// The simulation at the cut, simulating when a change cleared it.
    fn current(&mut self) -> Result<&Simulation, EngineError> {
        if self.sim.is_none() {
            self.sim = Some(self.simulate(&self.commands)?);
        }
        Ok(self.sim.as_ref().expect("set above"))
    }

    /// `cmd` with the id the next order gets (every order and legacy open took one), if it
    /// is an order. An order that opens or adds is refused when its cost (quantity × its
    /// limit price, or the close for a market order, plus the fee, rounded up) is more than
    /// the free funds; a modify of such a pending order, when its extra cost is. Reducing
    /// orders reserve nothing.
    fn numbered(&mut self, mut cmd: Command) -> Result<Command, EngineError> {
        let close = revealed(self.base, &self.candles, self.cut)
            .last()
            .map_or(0, |c| c.close);
        let (account, (price_scale, qty_scale)) = (self.account, scales(&self.instrument));
        let given = self
            .commands
            .iter()
            .filter(|c| matches!(c, Command::Order { .. } | Command::Open { .. }))
            .count();
        let sim = self.current()?;
        let entry = |side: OrderSide| sim.position.as_ref().is_none_or(|p| p.side == side.opens());
        // A quantity or price the book refuses gets its own refusal from the simulation.
        let cost = |qty: i64, price: i64| {
            (qty > 0 && price > 0).then(|| order_cost(account, qty_scale, qty, price))
        };
        let extra = match &mut cmd {
            Command::Order {
                id,
                side,
                qty,
                price,
                ..
            } => {
                *id = u32::try_from(given + 1).unwrap_or(u32::MAX);
                entry(*side)
                    .then(|| cost(*qty, price.unwrap_or(close)))
                    .flatten()
            }
            Command::Modify { id, price, qty, .. } => sim
                .orders
                .iter()
                .find(|o| o.id == *id && entry(o.side))
                .and_then(|o| {
                    let new = cost(qty.unwrap_or(o.qty), price.unwrap_or(o.price))?;
                    Some(new - cost(o.qty, o.price)?)
                }),
            _ => None,
        };
        if let Some(extra) = extra.filter(|&x| x > i128::from(sim.free)) {
            let extra = i64::try_from(extra).unwrap_or(i64::MAX);
            return Err(EngineError::Replay(format!(
                "not enough funds: the order needs {}, {} is free",
                format_scaled(extra, price_scale),
                format_scaled(sim.free, price_scale)
            )));
        }
        Ok(cmd)
    }

    /// Adds base candles newer than the last one (a candle with its open time replaces it)
    /// up to the limit.
    fn append(&mut self, candles: &[Candle]) {
        let mut changed = false;
        for c in candles {
            let last = self.candles.last().copied();
            match last {
                Some(l) if l.open_time > c.open_time || l == *c => {}
                Some(l) if l.open_time == c.open_time => {
                    *Arc::make_mut(&mut self.candles)
                        .last_mut()
                        .expect("a last candle") = *c;
                    changed = true;
                }
                _ if self.candles.len() >= MAX_CANDLES => break,
                _ => {
                    Arc::make_mut(&mut self.candles).push(*c);
                    changed = true;
                }
            }
        }
        if changed {
            self.sim = None;
            self.version += 1;
        }
    }

    /// Shows a followed session at `cut`, at most the agent's: the agent's commands and
    /// marks made up to it, and the agent's catch-up once there. Returns whether anything
    /// changed.
    fn show(&mut self, cut: i64) -> bool {
        let Some(f) = &self.follows else {
            return false;
        };
        let cut = cut.min(f.cut);
        let commands: Vec<Command> = f
            .commands
            .iter()
            .filter(|c| c.time() <= cut)
            .cloned()
            .collect();
        // Marks are in time order.
        let marks = &f.marks[..f.marks.partition_point(|m| m.time <= cut)];
        let caught_up_at = f.caught_up_at.filter(|_| cut == f.cut);
        let trades =
            (cut, &commands, caught_up_at) != (self.cut, &self.commands, self.caught_up_at);
        if !trades && self.marks == marks {
            return false;
        }
        if self.marks != marks {
            self.marks = marks.to_vec();
        }
        if trades {
            self.cut = cut;
            self.commands = commands;
            self.caught_up_at = caught_up_at;
            self.sim = None;
        }
        self.version += 1;
        true
    }

    /// Why the owner cannot step, trade, mark or re-base this session: it is followed or
    /// reviewed.
    fn watched(&self) -> Result<(), EngineError> {
        match self.follows.as_ref().map(|f| &f.source) {
            Some(Source::Row { .. }) => Err(following_error()),
            Some(Source::Review) => Err(reviewing_error()),
            None if self.agent => Err(EngineError::Replay(
                "this replay is an agent's session; start a replay of your own to trade".into(),
            )),
            None => Ok(()),
        }
    }

    /// No bar is left to step to and none can load, or the backtest ended at real time: the
    /// owner can no longer move it, so it can be reviewed.
    fn finished(&self) -> bool {
        self.agent
            || self.caught_up_at.is_some()
            || (self.revealed_len() == self.candles.len() && !self.wants_more())
    }

    /// Shows the watched session at `cut`, a base close time from the start to the target's
    /// cut, and pauses it. Never past the target, so no candle the hash did not confirm is
    /// shown.
    /// Returns whether the pause or the shown cut changed.
    fn seek(&mut self, cut: i64) -> Result<bool, EngineError> {
        let (start, base) = (self.start, self.base);
        let i = self
            .candles
            .partition_point(|c| base.close_time(c.open_time) < cut);
        let on_bar = self
            .candles
            .get(i)
            .is_some_and(|c| base.close_time(c.open_time) == cut);
        let f = self.follows.as_mut().ok_or_else(not_watched)?;
        if cut > f.cut {
            return Err(EngineError::Replay(format!(
                "the shown cut goes up to {}, where the session stands now; {cut} is after it",
                f.cut
            )));
        }
        if cut < start {
            return Err(EngineError::Replay(format!(
                "the shown cut cannot go before the session's start {start}; {cut} is before it"
            )));
        }
        if !on_bar {
            return Err(EngineError::Replay(format!(
                "{cut} is not the close time of a {} bar of the session",
                base.code()
            )));
        }
        if f.paused && cut == self.cut {
            return Ok(false);
        }
        f.paused = true;
        f.control += 1;
        self.show(cut);
        Ok(true)
    }

    /// Shows the watched session one base bar later (`forward`) or earlier, and pauses it.
    fn step_shown(&mut self, forward: bool) -> Result<bool, EngineError> {
        let f = self.follows.as_ref().ok_or_else(not_watched)?;
        let n = self.revealed_len();
        let cut = if forward {
            if self.cut >= f.cut {
                return Err(EngineError::Replay(
                    match f.source {
                        Source::Row { .. } => {
                            "the shown cut is at the last bar there is; nothing comes after it yet"
                        }
                        Source::Review => {
                            "the shown cut is at the session's last bar; nothing comes after it"
                        }
                    }
                    .into(),
                ));
            }
            self.next_cut()
        } else {
            if self.cut <= self.start {
                return Err(EngineError::Replay(
                    "the shown cut is at the session's start; nothing comes before it".into(),
                ));
            }
            // The session reveals at least the candle closing at its start, and more here.
            self.base.close_time(self.candles[n - 2].open_time)
        };
        self.seek(cut)
    }

    /// The shown cut is the time of a note ([`MarkBody::Note`]).
    fn on_note(&self) -> bool {
        self.marks
            .iter()
            .rev()
            .take_while(|m| m.time == self.cut)
            .any(|m| matches!(m.body, MarkBody::Note { .. }))
    }

    /// The mark `body` made now, with its time and, for a drawing or an indicator, its id;
    /// refused as [`Engine::replay_mark`] says.
    fn mark(&self, body: MarkBody) -> Result<marks::Mark, EngineError> {
        self.watched()?;
        if self.caught_up_at.is_some() {
            return Err(caught_up_error("marks"));
        }
        let body = match body {
            MarkBody::Draw { shape, label, .. } => MarkBody::Draw {
                id: marks::next_id(&self.marks, false),
                shape,
                label,
            },
            MarkBody::IndicatorOn { module, params, .. } => MarkBody::IndicatorOn {
                id: marks::next_id(&self.marks, true),
                module,
                params,
            },
            other => other,
        };
        let mark = marks::Mark {
            time: self.cut,
            body,
        };
        marks::check(&self.marks, &mark, self.base, &self.candles).map_err(EngineError::Replay)?;
        Ok(mark)
    }

    /// The active session drawing `id` at the cut.
    fn drawing(&self, id: &str) -> Option<Shape> {
        if !id.starts_with('d') {
            return None;
        }
        marks::view(&self.marks, self.cut)
            .drawings
            .into_iter()
            .find(|d| d.id == id)
            .map(|d| d.shape)
    }

    /// The cut one loaded base candle after this one, or this one at the last candle.
    fn next_cut(&self) -> i64 {
        self.candles
            .get(self.revealed_len())
            .map_or(self.cut, |c| self.base.close_time(c.open_time))
    }
}

impl Session {
    /// A snapshot of the revealed bars of `tf`, which must build from the base.
    fn bars(&self, tf: Timeframe) -> Result<ReplayBars, EngineError> {
        check_view(self.base, tf)?;
        Ok(ReplayBars {
            instrument: self.instrument.clone(),
            session: self.id,
            cut: self.cut,
            base: self.base,
            tf,
            candles: Arc::clone(&self.candles),
            len: self.revealed_len(),
            view: (tf != self.base).then(|| self.ready(tf)).flatten(),
            prefix: self.prefix.get(&tf).cloned(),
        })
    }

    /// The row of this session for the agent table; the writer sets `updated_at`.
    pub(crate) fn agent_row(
        &self,
        id: &str,
        anonymize: bool,
        allow_short: bool,
    ) -> AgentSessionRow {
        AgentSessionRow {
            id: id.to_owned(),
            instrument: self.instrument.id.clone(),
            price_scale: u32::from(self.instrument.price_scale),
            base: self.base,
            start: self.start,
            cut: self.cut,
            caught_up_at: self.caught_up_at,
            anonymize,
            allow_short,
            commands: self.commands.clone(),
            marks: self.marks.clone(),
            candle_hash: candle_hash(Session::agent_span(
                self.base,
                &self.candles,
                self.start,
                self.cut,
            )),
            active: true,
            updated_at: 0,
        }
    }
}

impl Shared {
    fn session(&self) -> MutexGuard<'_, Option<Session>> {
        self.replay.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The revealed bars of `tf` of the open replay, if it replays `id` and holds its live
    /// data back (not caught up). Indicators and position outcomes read these instead of
    /// the cache, so they never see data after the cut (ADR 0005, decision 5). A `tf` that
    /// cannot be built from the base is an error, never the cache. Only an `Arc` is cloned
    /// under the lock; the work on the bars runs without it, so a step never waits for it.
    pub(crate) fn replay_bars(
        &self,
        id: &InstrumentId,
        tf: Timeframe,
    ) -> Result<Option<ReplayBars>, EngineError> {
        let guard = self.session();
        let Some(s) = guard
            .as_ref()
            .filter(|s| s.instrument.id == *id && !s.caught_up())
        else {
            return Ok(None);
        };
        s.bars(tf).map(Some)
    }

    /// The revealed bars of the open replay at `tf`, a timeframe that builds from the base
    /// (the base candles aggregated; the last bar may be forming), also once it has caught up
    /// (when [`Shared::replay_bars`] leaves the chart to the cache), never the cache. An agent
    /// session reads these.
    pub(crate) fn session_bars_at(&self, tf: Timeframe) -> Result<ReplayBars, EngineError> {
        let guard = self.session();
        let s = guard.as_ref().ok_or_else(no_session)?;
        s.bars(tf)
    }

    /// The session's active mark indicators at its cut and a snapshot of its revealed bars of
    /// `tf`, also once it has caught up, with the session's id and version they are of.
    pub(crate) fn session_mark_indicators(
        &self,
        tf: Timeframe,
    ) -> Result<(u64, u64, Vec<ViewIndicator>, ReplayBars), EngineError> {
        let guard = self.session();
        let s = guard.as_ref().ok_or_else(no_session)?;
        let active = marks::view(&s.marks, s.cut).indicators;
        Ok((s.id, s.version, active, s.bars(tf)?))
    }

    /// Live events of this instrument are held back while it is replayed, until the replay
    /// has caught up with them.
    pub(crate) fn replaying(&self, id: &InstrumentId) -> bool {
        self.session()
            .as_ref()
            .is_some_and(|s| s.instrument.id == *id && !s.caught_up())
    }
}

/// The instrument's `(price_scale, qty_scale)`.
fn scales(instrument: &Instrument) -> (u8, u8) {
    (instrument.price_scale, instrument.qty_scale)
}

/// The account a new session starts with: the default balance and fee.
fn default_account(price_scale: u8) -> Account {
    Account {
        fee_ppm: DEFAULT_FEE_PPM,
        ..legacy_account(price_scale)
    }
}

/// What an order of `qty` at `price` ties up with its fee, in quote price ticks rounded up:
/// `qty × price × (10^6 + fee_ppm) / (10^qty_scale × 10^6)`. Both are above 0.
fn order_cost(account: Account, qty_scale: u8, qty: i64, price: i64) -> i128 {
    const PPM: i128 = 1_000_000;
    let unit = 10_i128
        .saturating_pow(u32::from(qty_scale))
        .saturating_mul(PPM);
    let m = i128::from(qty)
        .saturating_mul(i128::from(price))
        .saturating_mul(PPM + i128::from(account.fee_ppm));
    m.div_euclid(unit) + i128::from(m.rem_euclid(unit) != 0)
}

/// What a re-base works from, copied out of the lock.
struct Snapshot {
    id: u64,
    version: u64,
    instrument: Instrument,
    base: Timeframe,
    candles: Arc<Vec<Candle>>,
    start: i64,
    cut: i64,
    commands: Vec<Command>,
    account: Account,
    marks: Vec<marks::Mark>,
    live: bool,
}

impl Engine {
    pub(crate) fn with_session<T>(
        &self,
        f: impl FnOnce(&mut Session) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        f(self.shared.session().as_mut().ok_or_else(no_session)?)
    }

    /// Starts a replay stepping `base` at the cached candle that opens at `start_time`,
    /// with up to [`REPLAY_CONTEXT`] candles before it and every closed cached candle after
    /// it (within the file limit). Replaces any open replay. Returns the state of `base`
    /// with every revealed bar; a start at the newest candle has caught up at once.
    pub async fn replay_start(
        &self,
        id: &InstrumentId,
        base: Timeframe,
        start_time: i64,
    ) -> Result<ReplayState, EngineError> {
        let key = id.clone();
        let (instrument, context, mut rest) = blocking(&self.shared.store, move |s| {
            let instrument = s.instrument(&key)?;
            let context = s.candles_before(&key, base, Some(start_time), REPLAY_CONTEXT)?;
            let room = MAX_CANDLES - context.len();
            let rest =
                s.scan_candles_between(&key, base, start_time.saturating_sub(1), i64::MAX, |it| {
                    it.take(room).collect::<Vec<_>>()
                })?;
            Ok((instrument, context, rest))
        })
        .await?;
        let instrument = instrument.ok_or_else(|| EngineError::UnknownInstrument(id.clone()))?;
        // The newest cached candle may have been stored while it was still forming.
        closed_by(&mut rest, base, self.now_ms());
        let Some(first) = rest.first().filter(|c| c.open_time == start_time) else {
            return Err(EngineError::Replay(format!(
                "no cached {} bar opens at {start_time}",
                base.code()
            )));
        };
        let start = base.close_time(first.open_time);
        let mut candles = context;
        candles.extend(rest);
        let session = Session {
            id: next_session_id(),
            live: self.provider(&id.source).provider().is_some(),
            account: default_account(instrument.price_scale),
            instrument,
            base,
            candles: Arc::new(candles),
            start,
            cut: start,
            commands: Vec::new(),
            sim: None,
            caught_up_at: None,
            newer_error: None,
            version: 0,
            view: None,
            prefix: HashMap::new(),
            follows: None,
            marks: Vec::new(),
            marks_view: None,
            agent: false,
        };
        *self.shared.session() = Some(session);
        // The last session's mark indicator results go with it.
        self.indicators.clear_mark_memo();
        let _ = self.load_newer().await;
        self.replay_state(base, 0, 0)
    }

    /// Reveals up to `n` more base candles; returns the cut. Once every loaded candle is
    /// revealed it loads newer ones; with none left the replay has caught up. Refused once
    /// caught up (or for a file saved after catching up). The step stands when newer
    /// candles cannot be loaded: the state reports why (`newer_error`) and the next step
    /// tries again.
    pub async fn replay_step(&self, n: u32) -> Result<i64, EngineError> {
        let sid = self.with_session(|s| {
            s.watched()?;
            match s.caught_up_at {
                Some(_) => Err(caught_up_error("steps")),
                None => Ok(s.id),
            }
        })?;
        // A load that failed at the last step is tried again first, so this step can reveal;
        // failing again, it is not asked twice in one step.
        let failed = self.load_newer().await;
        let cut = self.with_session(|s| {
            // Replaced, re-based or watched meanwhile: this step was for another session.
            if s.id != sid {
                return Err(changed_while_stepping());
            }
            s.watched()?;
            if s.caught_up_at.is_some() {
                return Ok(s.cut); // that load found nothing newer: caught up
            }
            let shown = s.revealed_len();
            let next = shown.saturating_add(n as usize).min(s.candles.len());
            if next > shown {
                s.cut = s.base.close_time(s.candles[next - 1].open_time);
                s.sim = None;
                s.version += 1;
            }
            Ok(s.cut)
        })?;
        if !failed {
            self.load_newer().await;
        }
        Ok(cut)
    }

    /// Reveals base bars one at a time until `until` holds on the new bar, the open trade
    /// exits, `max_bars` (1..=MAX_STEP_UNTIL) are revealed, or no bar is left.
    ///
    /// `None` is a plain step of `max_bars` that still stops when the trade exits. A marker
    /// counts only on the last revealed base bar, computed over the revealed bars; a touch
    /// is the level of an `hline`, `hray`, `trend` or `channel` (either edge) drawing of the
    /// replayed pair, or of a level or trend drawing of the session, at the bar's open time
    /// inside the bar's range, or strictly between the close before and its open (a gap;
    /// [`Watch::touch`]); a zone of the
    /// session is touched when the bar's range meets it within its time span ([`zone_touch`],
    /// the candidate's level is the zone's price nearest the bar's open). An
    /// unknown module, parameters it does not take, or a drawing that does not exist, is on
    /// another pair or is of another kind, is refused before any step. On one bar a trade
    /// exit comes first, then catching up (the backtest is finished, so the bar is not
    /// checked), then the condition. A step that reveals nothing returns `CaughtUp` or
    /// `AtEnd` with `bars: 0`; like [`Engine::replay_step`], a session that had already
    /// caught up refuses. When newer candles fail to load the loop stops at `AtEnd` with
    /// what it revealed, and the state's `newer_error` says why.
    pub async fn replay_step_until(
        &self,
        until: Option<Until>,
        max_bars: u32,
    ) -> Result<StepOutcome, EngineError> {
        if !(1..=MAX_STEP_UNTIL).contains(&max_bars) {
            return Err(EngineError::Replay(format!(
                "a step reveals 1 to {MAX_STEP_UNTIL} bars, not {max_bars}"
            )));
        }
        let (sid, pair, scale, base) = self.with_session(|s| {
            s.watched()?;
            match s.caught_up_at {
                Some(_) => Err(caught_up_error("steps")),
                None => Ok((
                    s.id,
                    s.instrument.id.clone(),
                    s.instrument.price_scale,
                    s.base,
                )),
            }
        })?;
        let check = match until {
            None => Check::Plain,
            Some(Until::Marker {
                module,
                params,
                shapes,
                anon,
            }) => {
                self.check_indicator_params(&module, &params).await?;
                Check::Marker {
                    module,
                    params,
                    shapes,
                    anon,
                }
            }
            Some(Until::Touch { drawing }) => {
                let shape = self.with_session(|s| Ok(s.drawing(&drawing)))?;
                let target = match shape {
                    Some(Shape::Zone { a, b, extend_right }) => Target::Zone { a, b, extend_right },
                    Some(line) => {
                        Target::Line(Watch::One(line.level().expect("a level or a trend")))
                    }
                    None => {
                        let (key, id) = (pair.clone(), drawing.clone());
                        let body = blocking(&self.shared.store, move |s| {
                            drawing_body(s, &key, scale, &id)
                        })
                        .await?
                        .map_err(EngineError::Replay)?;
                        let watch = Watch::of_drawing(&body).ok_or_else(|| {
                            EngineError::Replay(
                                "a step can stop at a touch of a line only: hline, hray, trend or channel"
                                    .into(),
                            )
                        })?;
                        Target::Line(watch)
                    }
                };
                Check::Touch { drawing, target }
            }
        };
        let (mut cut, mut open) = self.with_session(|s| match s.id == sid {
            true => Ok((s.cut, s.last_reason()? == Some(ExitReason::Open))),
            false => Err(changed_while_stepping()),
        })?;
        let (mut bars, mut hit) = (0, None);
        let stopped = loop {
            self.replay_step(1).await?;
            let st = self.with_session(|s| {
                if s.id != sid {
                    return Err(changed_while_stepping());
                }
                let n = s.revealed_len();
                Ok(Stepped {
                    cut: s.cut,
                    caught_up: s.caught_up_at.is_some(),
                    left: n < s.candles.len() || (s.wants_more() && s.newer_error.is_none()),
                    reason: if open { s.last_reason()? } else { None },
                    // A session always reveals at least the candle closing at its start.
                    bar: s.candles[n - 1],
                    prev_close: n.checked_sub(2).map(|i| s.candles[i].close),
                })
            })?;
            if st.cut == cut {
                break if st.caught_up {
                    Stopped::CaughtUp
                } else {
                    Stopped::AtEnd
                };
            }
            (cut, bars) = (st.cut, bars + 1);
            if st.reason.is_some_and(ExitReason::is_closed) {
                break Stopped::TradeClosed;
            }
            open = st.reason == Some(ExitReason::Open);
            if st.caught_up {
                break Stopped::CaughtUp;
            }
            let candidate = match &check {
                Check::Plain => None,
                Check::Touch { drawing, target } => match target {
                    Target::Line(watch) => watch.touch(&st.bar, st.prev_close),
                    Target::Zone { a, b, extend_right } => {
                        zone_touch(*a, *b, *extend_right, &st.bar)
                    }
                }
                .map(|level| Candidate::Touch {
                    open_time: st.bar.open_time,
                    drawing: drawing.clone(),
                    level,
                }),
                Check::Marker {
                    module,
                    params,
                    shapes,
                    anon,
                } => {
                    let (_, computed) = self
                        .replay_indicator_at(base, module, params.clone(), 1, *anon)
                        .await?;
                    // Computed over this session at this cut, never over another one.
                    self.with_session(|s| match (s.id, s.cut) == (sid, cut) {
                        true => Ok(()),
                        false => Err(changed_while_stepping()),
                    })?;
                    // Only the last bar is kept, so every marker left is on it.
                    let marks: Vec<Mark> = match computed.last_time == st.bar.open_time {
                        true => computed
                            .series
                            .into_iter()
                            .flat_map(|out| match out.data {
                                SeriesData::Markers(marks) => marks,
                                SeriesData::Values(_) => Vec::new(),
                            })
                            .map(|m| Mark {
                                shape: m.shape,
                                text: m.text,
                            })
                            .collect(),
                        false => Vec::new(),
                    };
                    let fires = marks
                        .iter()
                        .any(|m| shapes.is_empty() || shapes.contains(&m.shape));
                    fires.then_some(Candidate::Markers {
                        open_time: st.bar.open_time,
                        marks,
                    })
                }
            };
            if candidate.is_some() {
                hit = candidate;
                break Stopped::Candidate;
            }
            if !st.left {
                break Stopped::AtEnd;
            }
            if bars == max_bars {
                break Stopped::MaxBars;
            }
        };
        Ok(StepOutcome {
            cut,
            bars,
            stopped,
            candidate: hit,
        })
    }

    /// When a session from the cache has revealed every loaded candle: loads the newer
    /// closed base candles, or, when there are none, marks it caught up at its cut. A
    /// failure is kept in the session (`newer_error`) for the UI to show; returns whether
    /// one happened.
    async fn load_newer(&self) -> bool {
        let Some((sid, inst, base, last, room)) = self.shared.session().as_ref().and_then(|s| {
            s.wants_more().then(|| {
                let last = s.candles.last().map_or(i64::MIN, |c| c.open_time);
                (
                    s.id,
                    s.instrument.clone(),
                    s.base,
                    last,
                    MAX_CANDLES - s.candles.len(),
                )
            })
        }) else {
            return false;
        };
        let newer = self
            .newer_candles(&inst, base, last, room.min(NEWER_BATCH))
            .await;
        let mut guard = self.shared.session();
        let Some(s) = guard.as_mut().filter(|s| s.id == sid && s.wants_more()) else {
            return false; // replaced or changed meanwhile
        };
        match newer {
            Ok(newer) if newer.is_empty() => {
                s.caught_up_at = Some(s.cut);
                s.sim = None;
                s.version += 1;
                s.newer_error = None;
            }
            Ok(newer) => {
                s.append(&newer);
                s.newer_error = None;
            }
            Err(e) => {
                s.newer_error = Some(e.to_string());
                return true;
            }
        }
        false
    }

    /// Closed base candles after the one opening at `last`, at most `room`: the cached
    /// ones when they follow it without a gap, else the provider's. The provider's are
    /// stored when they directly follow the newest cached candle of the pair (`last`), so
    /// the cached series stays contiguous and another process can rebuild the session from
    /// its cache; a window after a gap is kept in memory only. Empty means caught up: the
    /// candle after `last` has not closed yet.
    async fn newer_candles(
        &self,
        inst: &Instrument,
        base: Timeframe,
        last: i64,
        room: usize,
    ) -> Result<Vec<Candle>, EngineError> {
        let now = self.now_ms();
        let from = base.close_time(last);
        if base.close_time(from) > now {
            return Ok(Vec::new()); // the next candle has not closed: nothing to ask for
        }
        let key = inst.id.clone();
        let mut cached = blocking(&self.shared.store, move |s| {
            s.scan_candles_between(&key, base, last, i64::MAX, |it| {
                it.take(room).collect::<Vec<_>>()
            })
        })
        .await?;
        closed_by(&mut cached, base, now);
        let Some(provider) = self.provider(&inst.id.source).provider() else {
            return Ok(cached);
        };
        if cached.first().is_some_and(|c| c.open_time == from) {
            return Ok(cached);
        }
        match fetch_window(provider.as_ref(), inst, base, from, now, room).await {
            // Caught up only when no newer candle can have closed yet; nothing while one
            // has is a gap in the exchange's data or a bad answer, not real time.
            Ok(fetched) if fetched.is_empty() && base.close_time(from) <= now => {
                self.shared.note_ok();
                Err(EngineError::Replay(format!(
                    "no {} candle came from {from} on, though one has closed since; the next step asks again",
                    base.code()
                )))
            }
            Ok(fetched) => {
                self.shared.note_ok();
                if fetched.first().is_some_and(|c| c.open_time == from) {
                    self.store_following(&inst.id, base, last, &fetched).await?;
                }
                Ok(fetched)
            }
            Err(e) => {
                self.shared.note_error(&e);
                Err(EngineError::Replay(format!(
                    "the newest {} candles could not be loaded: {e}",
                    base.code()
                )))
            }
        }
    }

    /// Stores `window`, which starts right after the candle opening at `last`, when that
    /// candle is the newest cached one of the pair: the series then stays contiguous, as
    /// [`Engine::load_chart`] keeps it. Checked and written in one store call.
    async fn store_following(
        &self,
        id: &InstrumentId,
        base: Timeframe,
        last: i64,
        window: &[Candle],
    ) -> Result<(), EngineError> {
        let (key, window) = (id.clone(), window.to_vec());
        let stored = blocking(&self.shared.store, move |s| {
            if s.newest_open_time(&key, base)? != Some(last) {
                return Ok(false);
            }
            s.upsert_candles(&key, base, &window).map(|()| true)
        })
        .await?;
        if stored {
            self.shared.drop_bars(id, base);
        }
        Ok(())
    }

    /// Changes the step resolution to `base`, keeping the cut, the start and the commands
    /// (they are times). A lower base loads its candles (the cache, else the provider) from
    /// before the start to the newest closed one (to the last candle for a file); a higher
    /// one is built from the current candles and needs the cut on its boundary. The
    /// commands play again on the new candles; a session they do not fit is refused and
    /// stays as it was. Returns the state of `base` with every revealed bar.
    pub async fn replay_set_base(&self, base: Timeframe) -> Result<ReplayState, EngineError> {
        let snap = self.with_session(|s| {
            s.watched()?;
            Ok(Snapshot {
                id: s.id,
                version: s.version,
                instrument: s.instrument.clone(),
                base: s.base,
                candles: Arc::clone(&s.candles),
                start: s.start,
                cut: s.cut,
                commands: s.commands.clone(),
                account: s.account,
                marks: s.marks.clone(),
                // A finished backtest loads nothing past its cut, as a file does not.
                live: s.live && s.caught_up_at.is_none(),
            })
        })?;
        let (old, new) = (snap.base.code(), base.code());
        if base == snap.base {
            return self.replay_state(base, 0, 0);
        }
        let candles = if snap.base.builds_from(base) {
            self.lower_candles(&snap, base).await?
        } else if base.builds_from(snap.base) {
            // On the new base's boundary only: a snap down would hide candles already seen,
            // a snap up would show unseen ones.
            if base.bucket_start(snap.cut) != snap.cut {
                return Err(EngineError::Replay(format!(
                    "the replay is at {}, inside a {new} candle; step to {} first, where it closes",
                    snap.cut,
                    base.bucket_end(snap.cut)
                )));
            }
            higher_candles(&snap.candles, snap.base, base).map_err(EngineError::Replay)?
        } else {
            return Err(EngineError::Replay(format!(
                "a replay of {old} candles cannot step {new} candles: their boundaries do not line up"
            )));
        };
        let close = |c: &Candle| base.close_time(c.open_time);
        // A gap in the new candles moves the start up and the cut down to candles it has.
        let start = candles
            .iter()
            .map(close)
            .find(|&t| t >= snap.start)
            .unwrap_or(snap.start);
        let cut = revealed(base, &candles, snap.cut)
            .last()
            .map_or(snap.cut, close);
        let cannot =
            |e: String| EngineError::Replay(format!("the replay cannot step {new} candles: {e}"));
        let sim = simulate(
            base,
            &candles,
            start,
            cut,
            scales(&snap.instrument),
            snap.account,
            &snap.commands,
        )
        .map_err(cannot)?;
        // Marks keep their times: each must be a close time and its anchors open times there.
        marks::check_all(&snap.marks, base, &candles, start, cut).map_err(cannot)?;
        {
            let mut guard = self.shared.session();
            let s = guard
                .as_mut()
                .filter(|s| s.id == snap.id && s.version == snap.version)
                .ok_or_else(|| {
                    EngineError::Replay(
                        "the replay changed while it was re-based; change the update interval again"
                            .into(),
                    )
                })?;
            s.id = next_session_id();
            s.view = None;
            s.prefix.clear();
            s.base = base;
            s.candles = Arc::new(candles);
            s.start = start;
            s.cut = cut;
            // A finished backtest stays finished, at the cut on the new candles.
            s.caught_up_at = s.caught_up_at.map(|_| cut);
            s.sim = Some(if s.caught_up_at.is_some() {
                sim.at_real_time()
            } else {
                sim
            });
        }
        let _ = self.load_newer().await;
        self.replay_state(base, 0, 0)
    }

    /// Candles of the lower `base` for a re-base: from before the start (the old context's
    /// span, at most [`REBASE_CONTEXT`]) to a page past the cut ([`AHEAD`]; steps load the
    /// rest as they reach it), or to the old last candle for a session that loads nothing
    /// newer. The cache gives what it holds of that window and the provider only the parts
    /// before and after it. Refused when the part from the start to the cut (to the last
    /// candle for a session that loads nothing newer) does not fit [`MAX_CANDLES`].
    async fn lower_candles(
        &self,
        snap: &Snapshot,
        base: Timeframe,
    ) -> Result<Vec<Candle>, EngineError> {
        let new = base.code();
        let len = base
            .fixed_ms()
            .ok_or_else(|| EngineError::Replay(format!("cannot re-base to {new}")))?;
        // The new candle that closes at the start opens one length before it.
        let first = snap.start - len;
        let (held, end) = match snap.candles.last() {
            Some(c) if !snap.live => {
                let last = snap.base.close_time(c.open_time);
                (last, last)
            }
            _ => (snap.cut, (snap.cut + AHEAD as i64 * len).min(self.now_ms())),
        };
        if (held - first) / len > MAX_CANDLES as i64 {
            let most = MAX_CANDLES as i64 * len / DAY_MS;
            let span = (held - first + DAY_MS - 1) / DAY_MS;
            let to = if snap.live {
                "its cut"
            } else {
                "its last candle"
            };
            return Err(EngineError::Replay(format!(
                "a replay holds at most {MAX_CANDLES} candles: at {new} that is {most} days from its start to {to}, and this one spans {span} days; replay at a higher step or start later"
            )));
        }
        let end = end.min(first + MAX_CANDLES as i64 * len);
        let need = usize::try_from((end - first) / len).unwrap_or(MAX_CANDLES);
        let old_first = snap.candles.first().map_or(first, |c| c.open_time);
        let span = usize::try_from((first - old_first).max(0) / len).unwrap_or(0);
        let context = span.min(REBASE_CONTEXT).min(MAX_CANDLES - need);
        let from = first - context as i64 * len;
        let want = need + context;
        let key = snap.instrument.id.clone();
        let mut cached = blocking(&self.shared.store, move |s| {
            s.scan_candles_between(&key, base, from - 1, end, |it| {
                it.take(want).collect::<Vec<_>>()
            })
        })
        .await?;
        cached.retain(|c| base.close_time(c.open_time) <= end);
        let Some(provider) = self.provider(&snap.instrument.id.source).provider() else {
            return Ok(cached);
        };
        // The stored series is contiguous, so only the window's ends can be missing.
        let (head_to, tail_from) = match (cached.first(), cached.last()) {
            (Some(f), Some(l)) => (f.open_time, base.close_time(l.open_time)),
            _ => (end, end),
        };
        let head = self
            .window(provider.as_ref(), snap, base, from, head_to)
            .await?;
        let tail = self
            .window(provider.as_ref(), snap, base, tail_from, end)
            .await?;
        Ok([head, cached, tail].concat())
    }

    /// The provider's `base` candles that open at or after `from` and close by `to`, for a
    /// re-base (kept in memory only).
    async fn window(
        &self,
        provider: &dyn Provider,
        snap: &Snapshot,
        base: Timeframe,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>, EngineError> {
        let Some(n) = base
            .fixed_ms()
            .map(|len| (to - from) / len)
            .filter(|&n| n > 0)
        else {
            return Ok(Vec::new());
        };
        let n = usize::try_from(n).unwrap_or(MAX_CANDLES).min(MAX_CANDLES);
        match fetch_window(provider, &snap.instrument, base, from, to, n).await {
            Ok(fetched) => {
                self.shared.note_ok();
                Ok(fetched)
            }
            Err(e) => {
                self.shared.note_error(&e);
                Err(EngineError::Replay(format!(
                    "the {} candles could not be loaded: {e}",
                    base.code()
                )))
            }
        }
    }

    /// Appends a trade command given at the cut (its time must be the cut) if the session
    /// stays valid with it. An order gets the next id whatever id it carries, and one that
    /// opens or adds (or a modify of one) must fit the free funds ([`Session::numbered`]).
    /// Refused once caught up: the backtest is finished, and the live chart shows prices
    /// after the cut.
    pub fn replay_command(&self, cmd: Command) -> Result<(), EngineError> {
        self.with_session(|s| {
            s.watched()?;
            if s.caught_up_at.is_some() {
                return Err(caught_up_error("commands"));
            }
            // Only the bar on screen can be traded: a command made before a step has no say
            // over candles the user has seen since.
            if cmd.time() != s.cut {
                return Err(EngineError::Replay(format!(
                    "a command is given at the cut {}, not at {}",
                    s.cut,
                    cmd.time()
                )));
            }
            let cmd = s.numbered(cmd)?;
            let mut next = s.commands.clone();
            next.push(cmd);
            let sim = s.simulate(&next)?;
            s.commands = next;
            s.sim = Some(sim);
            s.version += 1;
            Ok(())
        })
    }

    /// Sets the session's balance (quote price ticks) and fee. Refused once an order or a
    /// legacy open was given (a new balance would make past orders bigger than the funds
    /// they had), and while the session is watched.
    pub fn replay_set_account(&self, account: Account) -> Result<(), EngineError> {
        self.with_session(|s| {
            s.watched()?;
            account.check().map_err(EngineError::Replay)?;
            if s.account_locked() {
                return Err(EngineError::Replay(
                    "the balance and fee are fixed after the first order".into(),
                ));
            }
            let old = std::mem::replace(&mut s.account, account);
            match s.simulate(&s.commands) {
                Ok(sim) => {
                    s.sim = Some(sim);
                    // A re-base must not overwrite it.
                    s.version += 1;
                    Ok(())
                }
                Err(e) => {
                    s.account = old;
                    Err(e)
                }
            }
        })
    }

    /// Appends a mark at the current cut and returns the id it gave, if any: the engine sets
    /// `time` to the cut and, for a `Draw` or an `IndicatorOn`, the id ([`marks::next_id`];
    /// the one passed is ignored). Refused while following, after catching up, and when
    /// [`marks::check`] refuses it; an `IndicatorOn` also needs an installed module that takes
    /// its parameters as given ([`Engine::check_indicator_params`]), so a stored mark always
    /// computes. A mark changes no trade.
    pub async fn replay_mark(&self, body: MarkBody) -> Result<Option<String>, EngineError> {
        let (sid, mark) = self.with_session(|s| Ok((s.id, s.mark(body.clone())?)))?;
        if let MarkBody::IndicatorOn { module, params, .. } = &mark.body {
            self.check_indicator_params(module, &crate::indicators::host_params(params))
                .await?;
        }
        #[cfg(test)]
        let _gate = self.mark_gate.read().await;
        self.with_session(|s| {
            // Replaced or re-based while the module was checked: the mark was for another one.
            if s.id != sid {
                return Err(changed_while_marking());
            }
            // Made again: the cut may have moved while the module was checked.
            let mark = s.mark(body)?;
            let id = match &mark.body {
                MarkBody::Draw { id, .. } | MarkBody::IndicatorOn { id, .. } => Some(id.clone()),
                _ => None,
            };
            s.marks.push(mark);
            // A re-base must not overwrite it.
            s.version += 1;
            Ok(id)
        })
    }

    /// The session as a chart of `tf` shows it: its revealed bars from index `cursor` on
    /// and the trades from index `trades_from` on (the UI passes how many bars and closed
    /// trades it already has; the last bar of a higher timeframe may be partial and change),
    /// and the statistics. `tf` must build from the base.
    pub fn replay_state(
        &self,
        tf: Timeframe,
        cursor: u32,
        trades_from: u32,
    ) -> Result<ReplayState, EngineError> {
        self.load_prefix(tf)?;
        self.with_session(|s| s.state(tf, cursor, trades_from))
    }

    /// Reads the session's prefix of `tf` from the cache, once per session id: the newest
    /// [`PAGE`] cached candles of `tf` that close by [`Session::prefix_needed`]'s time. The
    /// cache only (this runs on a blocking thread, not the network); without cached candles
    /// the chart starts at the aggregated bars as before. Neither lock is held while the
    /// other is taken.
    fn load_prefix(&self, tf: Timeframe) -> Result<(), EngineError> {
        let need = self
            .shared
            .session()
            .as_ref()
            .and_then(|s| s.prefix_needed(tf));
        let Some((session, id, by)) = need else {
            return Ok(());
        };
        let mut bars =
            lock(&self.shared.store).candles_before(&id, tf, Some(by), usize::from(PAGE))?;
        bars.retain(|c| tf.close_time(c.open_time) <= by);
        if let Some(s) = self.shared.session().as_mut().filter(|s| s.id == session) {
            s.set_prefix(tf, bars);
        }
        Ok(())
    }

    /// The default name of the session's file, `<symbol>-<base>.replay`, with only
    /// file-safe characters (a CSV symbol is whatever the user typed).
    pub fn replay_file_name(&self) -> Result<String, EngineError> {
        self.with_session(|s| Ok(file_name(&s.instrument.id.symbol, s.base)))
    }

    /// The `.replay` file: context and revealed candles, never a candle after the cut (so
    /// none after catching up, where the cut stopped), the catch-up time and the marks. A
    /// followed or reviewed session writes its target, the whole session, wherever the shown
    /// cut is.
    pub fn replay_export(&self) -> Result<Vec<u8>, EngineError> {
        self.with_session(|s| {
            let (cut, commands, marks, caught_up_at) = match &s.follows {
                Some(f) => (f.cut, &f.commands, &f.marks, f.caught_up_at),
                None => (s.cut, &s.commands, &s.marks, s.caught_up_at),
            };
            let file = ReplayFile {
                instrument: s.instrument.clone(),
                base: s.base,
                candles: revealed(s.base, &s.candles, cut).to_vec(),
                start: s.start,
                cut,
                commands: commands.clone(),
                caught_up_at,
                marks: marks.clone(),
                account: s.account,
            };
            Ok(file.to_json().into_bytes())
        })
    }

    /// Checks a `.replay` file and opens it as the session with its commands and marks,
    /// revealed up to its cut; candles the file has after the cut can be stepped to. It never
    /// loads newer candles. When the pair is stored, the session takes the stored instrument,
    /// and a file at another tick or lot size is rescaled to it, so drawings and outcomes of
    /// the pair stay at one scale; a file whose candles, commands or marks no longer fit after
    /// rounding is refused. A file at its last bar can be reviewed ([`Engine::replay_review`]).
    pub fn replay_open(&self, bytes: &[u8]) -> Result<ReplayState, EngineError> {
        let (mut file, _) = ReplayFile::from_json(bytes).map_err(EngineError::Replay)?;
        if let Some(inst) = lock(&self.shared.store).instrument(&file.instrument.id)? {
            let (ps, qs) = (inst.price_scale, inst.qty_scale);
            if (file.instrument.price_scale, file.instrument.qty_scale) != (ps, qs) {
                let at =
                    |e: String| EngineError::Replay(format!("at the stored price scale {ps}: {e}"));
                file = file
                    .rescaled(ps, qs)
                    .ok_or_else(|| at("a value does not fit".into()))?;
                check_candles(file.base, &file.candles).map_err(at)?;
                file.simulate().map_err(at)?;
                marks::check_all(&file.marks, file.base, &file.candles, file.start, file.cut)
                    .map_err(at)?;
            }
            file.instrument = inst;
        }
        let base = file.base;
        let mut session = Session {
            id: next_session_id(),
            instrument: file.instrument,
            base,
            candles: Arc::new(file.candles),
            start: file.start,
            cut: file.cut,
            commands: file.commands,
            account: file.account,
            sim: None,
            live: false,
            caught_up_at: file.caught_up_at,
            newer_error: None,
            version: 0,
            view: None,
            prefix: HashMap::new(),
            follows: None,
            marks: file.marks,
            marks_view: None,
            agent: false,
        };
        // The whole state is built and checked before the open session is replaced, so a
        // file the UI could not show leaves the session as it was.
        let state = session.state(base, 0, 0)?;
        js_safe(&state)?;
        *self.shared.session() = Some(session);
        // The last session's mark indicator results go with it.
        self.indicators.clear_mark_memo();
        Ok(state)
    }

    /// The replayed pair's drawings an alert can follow (see [`Watch::of_drawing`]), by
    /// drawing id, at the session's price scale. Other kinds are left out.
    pub async fn replay_line_drawings(&self) -> Result<Vec<(String, DrawingBody)>, EngineError> {
        let (pair, scale) =
            self.with_session(|s| Ok((s.instrument.id.clone(), s.instrument.price_scale)))?;
        blocking(&self.shared.store, move |s| {
            let mut out = Vec::new();
            for d in s.drawings(&pair)? {
                if let Ok(body) = drawing_body(s, &pair, scale, &d.id)?
                    && Watch::of_drawing(&body).is_some()
                {
                    out.push((d.id, body));
                }
            }
            Ok(out)
        })
        .await
    }

    /// Closes the session; live updates of its instrument flow again.
    pub fn replay_exit(&self) {
        *self.shared.session() = None;
        self.indicators.clear_mark_memo();
    }

    /// Opens row `id` as the app's session, read-only: candles from the cache, the row's
    /// cut, commands and marks, the hash and the marks checked. Steps, commands, marks and
    /// re-bases are refused while following.
    ///
    /// The session is built like [`Engine::replay_start`] (context before the start, the
    /// closed cached candles from it on) and never loads from the provider. It shows the
    /// agent's cut at once ("Live"); [`Engine::run_follow`] then moves it toward the agent's
    /// newer cuts. Replaces any open replay.
    pub async fn replay_follow(&self, id: &str) -> Result<ReplayState, EngineError> {
        let key = id.to_owned();
        let row = blocking(&self.shared.store, move |s| s.agent_session(&key))
            .await?
            .ok_or_else(|| EngineError::Replay(format!("no agent session {id}")))?;
        let (pair, base, start) = (row.instrument.clone(), row.base, row.start);
        let (instrument, mut candles, mut rest) = blocking(&self.shared.store, move |s| {
            let instrument = s.instrument(&pair)?;
            // The candle that closes at the start, and the context before it.
            let context = s.candles_before(&pair, base, Some(start), REPLAY_CONTEXT + 1)?;
            let room = MAX_CANDLES.saturating_sub(context.len());
            let rest = s.scan_candles_between(&pair, base, start - 1, i64::MAX, |it| {
                it.take(room).collect::<Vec<_>>()
            })?;
            Ok((instrument, context, rest))
        })
        .await?;
        let instrument =
            instrument.ok_or_else(|| EngineError::UnknownInstrument(row.instrument.clone()))?;
        closed_by(&mut rest, base, self.now_ms());
        candles.extend(rest);
        let candles = Arc::new(candles);
        if row.price_scale != u32::from(instrument.price_scale)
            || !same_candles(
                base,
                Arc::clone(&candles),
                start,
                row.cut,
                row.candle_hash.clone(),
            )
            .await?
        {
            return Err(follow_failed());
        }
        if !marks_fit(
            row.marks.clone(),
            base,
            Arc::clone(&candles),
            start,
            row.cut,
        )
        .await?
        {
            return Err(marks_failed());
        }
        let mut session = Session {
            id: next_session_id(),
            // An agent's session plays at the legacy account ([`Engine::replay_set_account`]).
            account: legacy_account(instrument.price_scale),
            instrument,
            base,
            candles,
            start,
            cut: row.cut,
            commands: row.commands.clone(),
            sim: None,
            live: false,
            caught_up_at: row.caught_up_at,
            newer_error: None,
            version: 0,
            view: None,
            prefix: HashMap::new(),
            marks: row.marks.clone(),
            follows: Some(Follow::of(row)),
            marks_view: None,
            agent: false,
        };
        let state = session.state(base, 0, 0)?;
        js_safe(&state)?;
        *self.shared.session() = Some(session);
        // The last session's mark indicator results go with it.
        self.indicators.clear_mark_memo();
        self.follow_started();
        Ok(state)
    }

    /// Puts a finished session (an opened file at its last bar, one that caught up, one left
    /// by Disconnect) in review: its own full state becomes the target, with no row behind
    /// it, and the shown cut goes back to its start, paused. Play, pause, seek and step then
    /// work as on a followed session. Refused for a session the owner can still step, and
    /// while following or reviewing. Returns the state at the start.
    pub fn replay_review(&self) -> Result<ReplayState, EngineError> {
        let state = self.with_session(|s| {
            // An agent's session left by Disconnect is for review only: it may.
            match s.follows.as_ref().map(|f| &f.source) {
                Some(Source::Row { .. }) => return Err(following_error()),
                Some(Source::Review) => return Err(reviewing_error()),
                None => {}
            }
            if !s.finished() {
                return Err(EngineError::Replay(
                    "a replay you can still step cannot be reviewed; step it to its end first"
                        .into(),
                ));
            }
            s.follows = Some(Follow {
                cut: s.cut,
                commands: s.commands.clone(),
                marks: s.marks.clone(),
                caught_up_at: s.caught_up_at,
                source: Source::Review,
                paused: true,
                control: 0,
            });
            let start = s.start;
            s.show(start);
            s.state(s.base, 0, 0)
        })?;
        self.follow_started();
        Ok(state)
    }

    /// Leaves the watch. From a followed agent's session it goes to a review of that session
    /// as it stood (the last row that matched), paused at its cut: the owner can play it back,
    /// save it or close it, but never step or trade in it. From a review it restores the full
    /// session.
    pub fn replay_unfollow(&self) {
        let moved = match self.shared.session().as_mut() {
            Some(s) => match s.follows.as_mut() {
                Some(f) if matches!(f.source, Source::Review) => {
                    let cut = f.cut;
                    s.show(cut);
                    s.follows = None;
                    // The status went away even when the shown state did not change.
                    true
                }
                Some(f) => {
                    (f.source, f.paused) = (Source::Review, true);
                    f.control += 1;
                    let cut = f.cut;
                    s.show(cut);
                    s.agent = true;
                    // Candles past the agent's cut were never confirmed: none is kept.
                    let keep = revealed(s.base, &s.candles, cut).len();
                    if keep < s.candles.len() {
                        Arc::make_mut(&mut s.candles).truncate(keep);
                        s.sim = None;
                        s.version += 1;
                    }
                    // The status changed even when the shown state did not.
                    true
                }
                None => false,
            },
            None => false,
        };
        self.follow_stopped(moved);
    }

    /// The id of the open session while it follows an agent's row or is reviewed.
    pub(crate) fn followed(&self) -> Option<u64> {
        self.shared
            .session()
            .as_ref()
            .filter(|s| s.follows.is_some())
            .map(|s| s.id)
    }

    /// Where session `sid` stands, `None` once it is no longer watched.
    pub(crate) fn follow_status(&self, sid: u64) -> Option<LoopStatus> {
        let guard = self.shared.session();
        let s = guard.as_ref().filter(|s| s.id == sid)?;
        let f = s.follows.as_ref()?;
        Some(LoopStatus {
            row: match &f.source {
                Source::Row { id, updated_at, .. } => Some((id.clone(), *updated_at)),
                Source::Review => None,
            },
            ended: f.ended(),
            behind: s.cut != f.cut,
            paused: f.paused,
            control: f.control,
        })
    }

    /// [`marks_fit`] for a followed row, counted in tests.
    async fn follow_marks_fit(
        &self,
        marks: Vec<marks::Mark>,
        base: Timeframe,
        candles: Arc<Vec<Candle>>,
        start: i64,
        cut: i64,
    ) -> Result<bool, EngineError> {
        #[cfg(test)]
        self.follow.marks_checks.fetch_add(1, Ordering::SeqCst);
        marks_fit(marks, base, candles, start, cut).await
    }

    /// Whether followed session `sid` shows the cut of one of the agent's notes.
    pub(crate) fn follow_on_note(&self, sid: u64) -> bool {
        self.shared
            .session()
            .as_ref()
            .filter(|s| s.id == sid && s.follows.is_some())
            .is_some_and(Session::on_note)
    }

    /// Where the shown cut of the followed or reviewed session stands; `None` when the
    /// session is neither.
    pub fn replay_follow_status(&self) -> Option<FollowStatus> {
        let guard = self.shared.session();
        let s = guard.as_ref()?;
        let f = s.follows.as_ref()?;
        let target = revealed(s.base, &s.candles, f.cut).len();
        Some(FollowStatus {
            behind: u32::try_from(target.saturating_sub(s.revealed_len())).unwrap_or(u32::MAX),
            paused: f.paused,
            reviewing: matches!(f.source, Source::Review),
            at_start: s.cut == s.start,
            at_target: s.cut == f.cut,
        })
    }

    /// Pauses (`true`) or resumes the shown cut of a followed or reviewed session. Paused, it
    /// stays where it is while the agent's rows are still read; resumed, it moves on at the
    /// follow speed. Sends `Changed`.
    pub fn replay_follow_pause(&self, paused: bool) -> Result<(), EngineError> {
        let changed = self.with_session(|s| {
            let f = s.follows.as_mut().ok_or_else(not_watched)?;
            if f.paused == paused {
                return Ok(false);
            }
            f.paused = paused;
            f.control += 1;
            Ok(true)
        })?;
        if changed {
            self.follow_controlled();
        }
        Ok(())
    }

    /// Shows the followed or reviewed session at `cut`, a base close time from its start to
    /// its target's cut (backwards too), exactly as it stood there, and pauses it. Sends
    /// `Changed`.
    pub fn replay_follow_seek(&self, cut: i64) -> Result<(), EngineError> {
        if self.with_session(|s| s.seek(cut))? {
            self.follow_controlled();
        }
        Ok(())
    }

    /// Moves the shown cut of the followed or reviewed session one base bar forward or back
    /// and pauses it; refused at the target's cut forward and at the start back. Sends
    /// `Changed`.
    pub fn replay_follow_step(&self, forward: bool) -> Result<(), EngineError> {
        if self.with_session(|s| s.step_shown(forward))? {
            self.follow_controlled();
        }
        Ok(())
    }

    /// Moves the shown cut of session `sid` one base bar toward the target, or to it with
    /// `jump`, unless it is paused. Returns whether the shown state changed.
    pub(crate) fn follow_move(&self, sid: u64, jump: bool) -> bool {
        let mut guard = self.shared.session();
        let Some(s) = guard.as_mut().filter(|s| s.id == sid) else {
            return false;
        };
        let Some(target) = s.follows.as_ref().filter(|f| !f.paused).map(|f| f.cut) else {
            return false;
        };
        let cut = if jump || s.cut > target {
            target
        } else {
            s.next_cut()
        };
        s.show(cut)
    }

    /// Takes the agent's `row` (`None`: it was deleted, so it ends) as the target of the
    /// followed session `sid` when its candles match this session's (extended from the cache,
    /// never the provider, once the agent's cut reaches the last loaded one) and its marks fit
    /// them ([`marks::check_all`]). A row that does not leaves the target and the shown bars,
    /// trades, statistics and marks as they were, drops the unchecked candles past the last
    /// good cut, and fails. Returns whether the shown state changed: the commands and marks
    /// at the shown cut may have.
    pub(crate) async fn follow_apply(
        &self,
        sid: u64,
        row: Option<AgentSessionRow>,
    ) -> Result<bool, EngineError> {
        let Some(row) = row else {
            if let Some(f) = self
                .shared
                .session()
                .as_mut()
                .filter(|s| s.id == sid)
                .and_then(|s| s.follows.as_mut())
                && let Source::Row { active, .. } = &mut f.source
            {
                *active = false;
            }
            return Ok(false);
        };
        let Some((instrument, base, start, old, confirmed)) =
            self.shared.session().as_ref().and_then(|s| {
                let f = s
                    .follows
                    .as_ref()
                    .filter(|f| s.id == sid && matches!(f.source, Source::Row { .. }))?;
                // The row's marks are the confirmed target's, and its cut is not before it.
                let confirmed = f.marks == row.marks && row.cut >= f.cut;
                Some((
                    s.instrument.clone(),
                    s.base,
                    s.start,
                    Arc::clone(&s.candles),
                    confirmed,
                ))
            })
        else {
            return Ok(false);
        };
        let fits = row.instrument == instrument.id
            && row.price_scale == u32::from(instrument.price_scale)
            && (row.base, row.start) == (base, start);
        // Once the agent revealed every loaded candle, the newer cached ones are read, as a
        // session from the cache reads them: up to its cut they are needed, past it they let
        // the state say what the agent's does (`at_end`).
        let candles = match old.last() {
            Some(last) if fits && base.close_time(last.open_time) <= row.cut => {
                let (key, after) = (instrument.id.clone(), last.open_time);
                let room = MAX_CANDLES.saturating_sub(old.len());
                let mut newer = blocking(&self.shared.store, move |s| {
                    s.scan_candles_between(&key, base, after, i64::MAX, |it| {
                        it.take(room).collect::<Vec<_>>()
                    })
                })
                .await?;
                closed_by(&mut newer, base, self.now_ms());
                if newer.is_empty() {
                    Arc::clone(&old)
                } else {
                    let mut all = Vec::with_capacity(old.len() + newer.len());
                    all.extend_from_slice(&old);
                    all.extend(newer);
                    Arc::new(all)
                }
            }
            _ => Arc::clone(&old),
        };
        let matches = fits
            && same_candles(
                base,
                Arc::clone(&candles),
                start,
                row.cut,
                row.candle_hash.clone(),
            )
            .await?;
        // Checked only over candles that match: they are the agent's. Marks equal to the
        // confirmed target's need no new check: they fit the candles up to its cut, and a row
        // is taken only over candles hash-confirmed from the start to its cut, which keep that
        // prefix (this loop only appends to it, or drops what lies past the last good cut), so
        // every anchor and every mark time is still a candle's open and close time there.
        let failed = if !matches {
            Some(follow_failed())
        } else if !confirmed
            && !self
                .follow_marks_fit(
                    row.marks.clone(),
                    base,
                    Arc::clone(&candles),
                    start,
                    row.cut,
                )
                .await?
        {
            Some(marks_failed())
        } else {
            None
        };
        let mut guard = self.shared.session();
        // Only this loop changes a followed session's candles, so they are still `old`.
        let Some(s) = guard.as_mut().filter(|s| {
            s.id == sid
                && s.follows
                    .as_ref()
                    .is_some_and(|f| matches!(f.source, Source::Row { .. }))
                && Arc::ptr_eq(&s.candles, &old)
        }) else {
            return Ok(false);
        };
        if let Some(failed) = failed {
            let keep = s.follows.as_ref().map_or(s.candles.len(), |f| {
                revealed(s.base, &s.candles, f.cut).len()
            });
            let dropped = keep < s.candles.len();
            // The candles past the last good cut were never checked: the next row reads them
            // from the cache again, so a cache that holds the agent's candles by then matches.
            if dropped {
                Arc::make_mut(&mut s.candles).truncate(keep);
                s.sim = None;
                s.version += 1;
            }
            if let Some(Follow {
                source: Source::Row {
                    active, updated_at, ..
                },
                ..
            }) = s.follows.as_mut()
            {
                // Row metadata, not candle data: an agent that ended still ends here.
                *updated_at = row.updated_at;
                *active = row.active;
            }
            return Err(failed);
        }
        if candles.len() != old.len() {
            s.candles = candles;
            s.sim = None;
            s.version += 1;
        }
        // The new target; whether the viewer paused, and where, stays.
        let Some(f) = s.follows.as_mut() else {
            return Ok(false);
        };
        let next = Follow::of(row);
        (f.cut, f.commands, f.marks, f.caught_up_at, f.source) = (
            next.cut,
            next.commands,
            next.marks,
            next.caught_up_at,
            next.source,
        );
        let cut = s.cut;
        Ok(s.show(cut))
    }
}

/// Candles of the higher `base` for a re-base, built from the `old` ones; a bucket they
/// cover only in part (at either end) is left out ([`aggregate`] drops the first one).
fn higher_candles(src: &[Candle], old: Timeframe, base: Timeframe) -> Result<Vec<Candle>, String> {
    let mut out = aggregate(src, old, base)?;
    if let (Some(l), Some(c)) = (out.last(), src.last())
        && base.bucket_end(l.open_time) > old.close_time(c.open_time)
    {
        out.pop();
    }
    Ok(out)
}

/// `<symbol>-<tf>.replay` keeping only A-Z, a-z, 0-9, `.`, `_` and `-` of the symbol, and no
/// leading dot (a hidden file); `replay` when nothing is left.
fn file_name(symbol: &str, tf: Timeframe) -> String {
    let safe: String = symbol
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    let safe = safe.trim_start_matches('.');
    let stem = if safe.is_empty() { "replay" } else { safe };
    format!("{stem}-{}.replay", tf.code())
}

#[cfg(test)]
mod tests {
    use sandchart_core::{Candle, Timeframe};

    use super::{file_name, higher_candles};

    /// The re-base cases of the replay fixture, which the browser mock's `mockHigher` is
    /// checked against too.
    #[test]
    fn higher_candles_match_the_fixture() {
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            base: String,
            tf: String,
            candles: Vec<[i64; 6]>,
            expect: Option<Vec<[i64; 6]>>,
            error: Option<String>,
        }
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../core/tests/fixtures/replay.json")).unwrap();
        let cases: Vec<Case> = serde_json::from_value(fixture["rebase"]["higher"].clone()).unwrap();
        assert!(cases.len() >= 3);
        let rows = |r: &[[i64; 6]]| -> Vec<Candle> {
            r.iter()
                .map(|&[open_time, open, high, low, close, volume]| Candle {
                    open_time,
                    open,
                    high,
                    low,
                    close,
                    volume,
                })
                .collect()
        };
        let tf = |c: &str| Timeframe::from_code(c).unwrap();
        for c in &cases {
            let got = higher_candles(&rows(&c.candles), tf(&c.base), tf(&c.tf));
            match (&c.expect, &c.error) {
                (Some(want), None) => assert_eq!(got.unwrap(), rows(want), "{}", c.name),
                (None, Some(msg)) => assert_eq!(got.unwrap_err(), *msg, "{}", c.name),
                _ => panic!("{}: needs exactly one of expect and error", c.name),
            }
        }
    }

    #[test]
    fn a_higher_view_is_aggregated_once_per_change_of_the_session() {
        use std::sync::Arc;

        use sandchart_core::{Instrument, InstrumentId};

        use super::Session;
        let h = 3_600_000;
        let candles: Vec<Candle> = (0..12)
            .map(|i| Candle {
                open_time: i * h,
                open: 10,
                high: 11,
                low: 9,
                close: 10,
                volume: 1,
            })
            .collect();
        let mut s = Session {
            id: 1,
            instrument: Instrument {
                id: InstrumentId {
                    source: "binance".into(),
                    symbol: "BTCUSDT".into(),
                },
                base: "BTC".into(),
                quote: "USDT".into(),
                price_scale: 2,
                qty_scale: 5,
            },
            base: Timeframe::H1,
            candles: Arc::new(candles),
            start: h,
            cut: 6 * h,
            commands: Vec::new(),
            account: sandchart_core::replay::legacy_account(2),
            sim: None,
            live: false,
            caught_up_at: None,
            newer_error: None,
            version: 0,
            view: None,
            prefix: std::collections::HashMap::new(),
            follows: None,
            marks: Vec::new(),
            marks_view: None,
            agent: false,
        };
        let a = s.aggregated(Timeframe::H4).unwrap();
        let b = s.state(Timeframe::H4, 0, 0).unwrap();
        assert!(Arc::ptr_eq(&a, &s.ready(Timeframe::H4).unwrap()), "kept");
        assert_eq!(b.bars, *a);
        assert_eq!(a.len(), 2);
        assert!(s.ready(Timeframe::H2).is_none(), "one timeframe at a time");
        // A step changes the session: the bars are built again, with the new candle.
        s.cut += h;
        s.version += 1;
        assert!(s.ready(Timeframe::H4).is_none());
        let c = s.aggregated(Timeframe::H4).unwrap();
        assert_eq!(c[1].volume, 3);
    }

    #[test]
    fn file_names_keep_only_safe_characters() {
        assert_eq!(file_name("BTCUSDT", Timeframe::H1), "BTCUSDT-1h.replay");
        assert_eq!(
            file_name("../a b/c:d.e_f-g", Timeframe::D1),
            "abcd.e_f-g-1d.replay"
        );
        assert_eq!(file_name("/ \\", Timeframe::H4), "replay-4h.replay");
    }

    /// `Engine::replay_step_until` over sessions opened from files of fixture or hand-made
    /// candles, with a fixed clock.
    mod until {
        use std::path::Path;
        use std::sync::Arc;

        use sandchart_core::drawing::{Anchor, Style};
        use sandchart_core::replay::{Command, ReplayFile};
        use sandchart_core::{
            Candle, Drawing, DrawingBody, Instrument, InstrumentId, Side, Timeframe,
        };
        use sandchart_indicators::{MarkerShape, ParamValue};

        use super::super::{Candidate, MAX_STEP_UNTIL, Mark, StepOutcome, Stopped, Until};
        use crate::{Engine, EngineError, lock};

        const M: i64 = 60_000;
        /// Far past every candle: a file session never loads newer ones anyway.
        const NOW: i64 = 1_800_000_000_000;
        const T0: i64 = 1_000 * M;

        fn pair(symbol: &str) -> InstrumentId {
            InstrumentId {
                source: "binance".into(),
                symbol: symbol.into(),
            }
        }

        fn instrument(symbol: &str) -> Instrument {
            Instrument {
                id: pair(symbol),
                base: "BTC".into(),
                quote: "USDT".into(),
                price_scale: 2,
                qty_scale: 5,
            }
        }

        fn engine() -> (Engine, tempfile::TempDir) {
            let dir = tempfile::tempdir().unwrap();
            let engine =
                Engine::open_with_clock(dir.path(), None, vec![], Arc::new(|| NOW)).unwrap();
            lock(&engine.shared.store)
                .upsert_instruments(&[instrument("BTCUSDT"), instrument("ETHUSDT")])
                .unwrap();
            (engine, dir)
        }

        /// Opens a 1m session of `candles` from a file, at `start` and cut `cut`.
        fn open(engine: &Engine, candles: Vec<Candle>, start: i64, cut: i64) {
            let inst = instrument("BTCUSDT");
            let file = ReplayFile {
                account: sandchart_core::replay::legacy_account(inst.price_scale),
                instrument: inst,
                base: Timeframe::M1,
                candles,
                start,
                cut,
                commands: Vec::new(),
                caught_up_at: None,
                marks: Vec::new(),
            };
            engine.replay_open(file.to_json().as_bytes()).unwrap();
        }

        /// The candles of the replay fixture case `name`, with its start.
        fn case(name: &str) -> (Vec<Candle>, i64) {
            let fixture: serde_json::Value =
                serde_json::from_str(include_str!("../../core/tests/fixtures/replay.json"))
                    .unwrap();
            let c = fixture["cases"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == name)
                .unwrap_or_else(|| panic!("no fixture case {name:?}"));
            assert_eq!(c["base"], "1m");
            let rows: Vec<[i64; 5]> = serde_json::from_value(c["candles"].clone()).unwrap();
            let candles = rows
                .iter()
                .map(|&[open_time, open, high, low, close]| Candle {
                    open_time,
                    open,
                    high,
                    low,
                    close,
                    volume: 0,
                })
                .collect();
            (candles, c["start"].as_i64().unwrap())
        }

        fn candle(i: i64, open: i64, high: i64, low: i64, close: i64) -> Candle {
            Candle {
                open_time: T0 + i * M,
                open,
                high,
                low,
                close,
                volume: 1,
            }
        }

        /// Closes of bar `i`.
        fn close_of(i: i64) -> i64 {
            T0 + (i + 1) * M
        }

        /// Bars 0..10 around 100; bar 10 wicks up to 150 and closes at 140; bars 11..15 around
        /// 140; bar 15 gaps up to 200 (low 195) and the rest stay there.
        fn shaped(n: i64) -> Vec<Candle> {
            (0..n)
                .map(|i| match i {
                    0..10 => candle(i, 100, 105, 95, 100),
                    10 => candle(i, 100, 150, 95, 140),
                    11..15 => candle(i, 140, 145, 135, 140),
                    _ => candle(i, 200, 205, 195, 200),
                })
                .collect()
        }

        async fn draw(engine: &Engine, id: &str, symbol: &str, body: DrawingBody) {
            engine
                .save_drawing(Drawing {
                    id: id.into(),
                    instrument: pair(symbol),
                    price_scale: 2,
                    body,
                    style: Style {
                        color: 0,
                        width: 1,
                        dash: false,
                    },
                    locked: false,
                    hidden: false,
                    z: 0,
                    updated_at: 0,
                })
                .await
                .unwrap();
        }

        async fn install_markers(engine: &Engine) {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../indicators/target/wasm32-wasip2/release/testguest_markers.wasm");
            let bytes = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "cannot read {}: {e}. Build the test guests first: \
                 cargo build --manifest-path indicators/Cargo.toml --target wasm32-wasip2 --release",
                path.display()
            )
        });
            engine.install_indicator(bytes).await.unwrap();
        }

        fn marker(shapes: Vec<MarkerShape>) -> Option<Until> {
            Some(Until::Marker {
                module: "test.markers".into(),
                params: Vec::new(),
                shapes,
                anon: None,
            })
        }

        fn touch(drawing: &str) -> Option<Until> {
            Some(Until::Touch {
                drawing: drawing.into(),
            })
        }

        fn outcome(cut: i64, bars: u32, stopped: Stopped) -> StepOutcome {
            StepOutcome {
                cut,
                bars,
                stopped,
                candidate: None,
            }
        }

        /// A candidate stop at a touch of `drawing` at `level`, on the bar closing at `cut`.
        fn touched(cut: i64, bars: u32, drawing: &str, level: i64) -> StepOutcome {
            StepOutcome {
                candidate: Some(Candidate::Touch {
                    open_time: cut - M,
                    drawing: drawing.into(),
                    level,
                }),
                ..outcome(cut, bars, Stopped::Candidate)
            }
        }

        /// A candidate stop at up markers with `texts`.
        fn marked(cut: i64, bars: u32, texts: &[&str]) -> StepOutcome {
            let marks = texts
                .iter()
                .map(|t| Mark {
                    shape: MarkerShape::Up,
                    text: Some((*t).into()),
                })
                .collect();
            StepOutcome {
                candidate: Some(Candidate::Markers {
                    open_time: cut - M,
                    marks,
                }),
                ..outcome(cut, bars, Stopped::Candidate)
            }
        }

        fn replay_err<T: std::fmt::Debug>(r: Result<T, EngineError>) -> String {
            match r {
                Err(EngineError::Replay(m) | EngineError::Indicator(m)) => m,
                other => panic!("expected a replay or indicator error, got {other:?}"),
            }
        }

        fn cut(engine: &Engine) -> i64 {
            engine.replay_state(Timeframe::M1, 0, 0).unwrap().cut
        }

        #[tokio::test]
        async fn plain_step_stops_when_the_trade_exits() {
            let (engine, _dir) = engine();
            for (name, bars) in [
                ("long stop: filled at the stop", 1),
                ("long take: hit on a later bar, filled at the take", 2),
            ] {
                let (candles, start) = case(name);
                open(&engine, candles, start, start);
                let open_long = Command::Open {
                    time: start,
                    side: Side::Long,
                    stop: 90,
                    take: 120,
                };
                engine.replay_command(open_long).unwrap();
                let got = engine.replay_step_until(None, 50).await.unwrap();
                assert_eq!(
                    got,
                    outcome(start + bars as i64 * M, bars, Stopped::TradeClosed),
                    "{name}"
                );
            }
            // Without a trade a plain step goes to the last candle, then reveals nothing.
            let at_end = 360_000;
            let got = engine.replay_step_until(None, 50).await.unwrap();
            assert_eq!(got, outcome(at_end, 1, Stopped::AtEnd));
            let got = engine.replay_step_until(None, 50).await.unwrap();
            assert_eq!(got, outcome(at_end, 0, Stopped::AtEnd));
        }

        #[tokio::test]
        async fn marker_stops_on_the_marker_bar() {
            // The test guest puts an up marker on every bar, so the first new bar is one.
            let (engine, _dir) = engine();
            install_markers(&engine).await;
            open(&engine, shaped(40), close_of(2), close_of(2));
            for shapes in [
                vec![],
                vec![MarkerShape::Up],
                vec![MarkerShape::Dot, MarkerShape::Up],
            ] {
                let before = cut(&engine);
                let got = engine.replay_step_until(marker(shapes), 10).await.unwrap();
                // The guest's text is the bar's index among the revealed bars.
                let index = ((before - T0) / M).to_string();
                assert_eq!(got, marked(before + M, 1, &[&index]));
            }
        }

        /// A candidate stops on the bar the module marks, not on the first new bar: with only
        /// the sweep on and a lookback of 3, `builtin.setups` marks bar 8 of a flat series
        /// (its low 90 is under the lows of 95 before it, and it closes back at 100), and no
        /// other bar.
        #[tokio::test]
        async fn a_candidate_is_the_marked_bar() {
            let (engine, _dir) = engine();
            let candles: Vec<Candle> = (0..30)
                .map(|i| match i {
                    8 => candle(i, 100, 105, 90, 100),
                    _ => candle(i, 100, 105, 95, 100),
                })
                .collect();
            open(&engine, candles, close_of(2), close_of(2));
            let sweep = || {
                Some(Until::Marker {
                    module: "builtin.setups".into(),
                    params: vec![
                        ("lookback".into(), ParamValue::Int(3)),
                        ("pullback".into(), ParamValue::Boolean(false)),
                    ],
                    shapes: Vec::new(),
                    anon: None,
                })
            };
            let got = engine.replay_step_until(sweep(), 20).await.unwrap();
            assert_eq!(got, marked(close_of(8), 6, &["SW"]));
            let got = engine.replay_step_until(sweep(), 10).await.unwrap();
            assert_eq!(got, outcome(close_of(18), 10, Stopped::MaxBars));
        }

        #[tokio::test]
        async fn marker_never_fires_stops_at_max_bars() {
            let (engine, _dir) = engine();
            install_markers(&engine).await;
            open(&engine, shaped(40), close_of(2), close_of(2));
            let got = engine
                .replay_step_until(marker(vec![MarkerShape::Down]), 10)
                .await
                .unwrap();
            assert_eq!(got, outcome(close_of(12), 10, Stopped::MaxBars));
            // An unknown module or a parameter it does not have is refused before any step.
            let unknown = Some(Until::Marker {
                module: "test.none".into(),
                params: Vec::new(),
                shapes: Vec::new(),
                anon: None,
            });
            let msg = replay_err(engine.replay_step_until(unknown, 10).await);
            assert!(msg.contains("no indicator \"test.none\""), "{msg}");
            let bad = Some(Until::Marker {
                module: "test.markers".into(),
                params: vec![("period".into(), ParamValue::Int(3))],
                shapes: Vec::new(),
                anon: None,
            });
            assert!(engine.replay_step_until(bad, 10).await.is_err());
            assert_eq!(cut(&engine), close_of(12), "nothing was stepped");
        }

        #[tokio::test]
        async fn touch_stops_on_wick_and_on_gap() {
            let (engine, _dir) = engine();
            let a = |i: i64, p: i64| Anchor { t: T0 + i * M, p };
            draw(&engine, "h150", "BTCUSDT", DrawingBody::Hline { p: 150 }).await;
            draw(&engine, "h170", "BTCUSDT", DrawingBody::Hline { p: 170 }).await;
            // 200 at bar 0 down to 100 at bar 10: above every high before bar 10.
            let falling = DrawingBody::Trend {
                a: a(0, 200),
                b: a(10, 100),
                extend_left: false,
                extend_right: false,
                log: false,
            };
            draw(&engine, "falling", "BTCUSDT", falling).await;
            // At 100, inside every bar of 0..10, but it ends at bar 1 and is not extended.
            let short = DrawingBody::Trend {
                a: a(0, 100),
                b: a(1, 100),
                extend_left: false,
                extend_right: false,
                log: false,
            };
            draw(&engine, "short", "BTCUSDT", short).await;

            open(&engine, shaped(40), close_of(2), close_of(2));
            // The wick of bar 10 reaches 150.
            let got = engine.replay_step_until(touch("h150"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(10), 8, "h150", 150));
            // Bar 15 opens at 200 over a close of 140 and never trades at 170: a gap.
            let got = engine.replay_step_until(touch("h170"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(15), 5, "h170", 170));

            open(&engine, shaped(40), close_of(2), close_of(2));
            let got = engine
                .replay_step_until(touch("falling"), 50)
                .await
                .unwrap();
            // The line's level at bar 10's open.
            assert_eq!(got, touched(close_of(10), 8, "falling", 100));
            // A trend line with no level at a bar's time does not touch it.
            open(&engine, shaped(40), close_of(2), close_of(2));
            let got = engine.replay_step_until(touch("short"), 5).await.unwrap();
            assert_eq!(got, outcome(close_of(7), 5, Stopped::MaxBars));
        }

        #[tokio::test]
        async fn touch_stops_on_a_channel_edge_and_a_horizontal_ray_from_its_anchor() {
            let (engine, _dir) = engine();
            let a = |i: i64, p: i64| Anchor { t: T0 + i * M, p };
            // Edges at 120 and 145: no bar before bar 10 reaches either, bar 10 spans both.
            let channel = DrawingBody::Channel {
                a: a(0, 120),
                b: a(5, 120),
                c: a(0, 145),
                extend_left: false,
                extend_right: true,
                mid: true,
                log: false,
            };
            draw(&engine, "ch", "BTCUSDT", channel).await;
            // At 140 from bar 12: bar 11 trades at 140 before the ray starts.
            draw(
                &engine,
                "ray",
                "BTCUSDT",
                DrawingBody::Hray { a: a(12, 140) },
            )
            .await;

            open(&engine, shaped(40), close_of(2), close_of(2));
            let got = engine.replay_step_until(touch("ch"), 50).await.unwrap();
            assert_eq!(
                got,
                touched(close_of(10), 8, "ch", 145),
                "the upper edge first"
            );
            let got = engine.replay_step_until(touch("ray"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(12), 2, "ray", 140));
        }

        #[tokio::test]
        async fn touch_stops_on_a_session_level_trend_and_zone() {
            use sandchart_core::marks::{MarkBody, Shape};
            let (engine, _dir) = engine();
            let a = |i: i64, p: i64| Anchor { t: T0 + i * M, p };
            let mark = async |shape: Shape| {
                let body = MarkBody::Draw {
                    id: String::new(),
                    shape,
                    label: None,
                };
                engine.replay_mark(body).await.unwrap().unwrap()
            };
            // An owner drawing with the same id loses to the session's while it is active.
            draw(&engine, "d1", "BTCUSDT", DrawingBody::Hline { p: 170 }).await;

            open(&engine, shaped(40), close_of(2), close_of(2));
            assert_eq!(mark(Shape::Level { p: 150 }).await, "d1");
            let got = engine.replay_step_until(touch("d1"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(10), 8, "d1", 150));
            // Erased, the id names the owner's line again: bar 15 gaps over 170.
            engine
                .replay_mark(MarkBody::Erase { id: "d1".into() })
                .await
                .unwrap();
            let got = engine.replay_step_until(touch("d1"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(15), 5, "d1", 170));

            // 200 at bar 0 falling 10 a bar, extended: 100 at bar 10, inside its range.
            open(&engine, shaped(40), close_of(2), close_of(2));
            let trend = Shape::Trend {
                a: a(0, 200),
                b: a(2, 180),
                extend_right: true,
            };
            assert_eq!(mark(trend).await, "d1");
            let got = engine.replay_step_until(touch("d1"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(10), 8, "d1", 100));
            // Not extended, it ends at bar 2: nothing after it touches.
            open(&engine, shaped(40), close_of(2), close_of(2));
            let short = Shape::Trend {
                a: a(0, 100),
                b: a(2, 100),
                extend_right: false,
            };
            mark(short).await;
            let got = engine.replay_step_until(touch("d1"), 5).await.unwrap();
            assert_eq!(got, outcome(close_of(7), 5, Stopped::MaxBars));

            // A zone from 190 to 210, extended: bar 15 trades in it, opening at 200.
            open(&engine, shaped(40), close_of(2), close_of(2));
            let zone = Shape::Zone {
                a: a(1, 190),
                b: a(2, 210),
                extend_right: true,
            };
            mark(zone).await;
            let got = engine.replay_step_until(touch("d1"), 50).await.unwrap();
            assert_eq!(got, touched(close_of(15), 13, "d1", 200));
            // A zone that ends at bar 2 is not touched after it, though its prices are traded.
            open(&engine, shaped(40), close_of(2), close_of(2));
            let ended = Shape::Zone {
                a: a(0, 96),
                b: a(2, 98),
                extend_right: false,
            };
            mark(ended).await;
            let got = engine.replay_step_until(touch("d1"), 5).await.unwrap();
            assert_eq!(got, outcome(close_of(7), 5, Stopped::MaxBars));
        }

        #[tokio::test]
        async fn touch_of_a_rectangle_is_refused() {
            let (engine, _dir) = engine();
            let rect = DrawingBody::Rect {
                a: Anchor { t: T0, p: 90 },
                b: Anchor {
                    t: T0 + 5 * M,
                    p: 110,
                },
                extend_right: false,
            };
            draw(&engine, "box", "BTCUSDT", rect).await;
            draw(&engine, "eth", "ETHUSDT", DrawingBody::Hline { p: 100 }).await;
            open(&engine, shaped(40), close_of(2), close_of(2));
            let msg = replay_err(engine.replay_step_until(touch("box"), 5).await);
            assert_eq!(
                msg,
                "a step can stop at a touch of a line only: hline, hray, trend or channel"
            );
            let msg = replay_err(engine.replay_step_until(touch("eth"), 5).await);
            assert_eq!(msg, "drawing eth is on another pair");
            let msg = replay_err(engine.replay_step_until(touch("none"), 5).await);
            assert_eq!(msg, "drawing none does not exist");
            assert_eq!(cut(&engine), close_of(2), "nothing was stepped");
        }

        #[tokio::test]
        async fn max_bars_zero_and_over_cap_are_refused() {
            let (engine, _dir) = engine();
            let msg = replay_err(engine.replay_step_until(None, 1).await);
            assert_eq!(msg, "no replay is open");
            open(&engine, shaped(40), close_of(2), close_of(2));
            for n in [0, MAX_STEP_UNTIL + 1] {
                let msg = replay_err(engine.replay_step_until(None, n).await);
                assert_eq!(msg, format!("a step reveals 1 to 5000 bars, not {n}"));
            }
            assert_eq!(cut(&engine), close_of(2));
            let got = engine
                .replay_step_until(None, MAX_STEP_UNTIL)
                .await
                .unwrap();
            assert_eq!(got, outcome(close_of(39), 37, Stopped::AtEnd));
        }

        #[tokio::test]
        async fn until_never_reads_past_the_cut() {
            // The furthest cut the script reaches is the close of bar 24; after it the second
            // session's bars cross every level and carry other prices.
            let last = 24;
            let calm = shaped(40);
            let wild: Vec<Candle> = calm
                .iter()
                .enumerate()
                .map(|(i, c)| match i as i64 > last {
                    true => Candle {
                        high: 10_000,
                        low: 1,
                        close: 5_000,
                        ..*c
                    },
                    false => *c,
                })
                .collect();
            let mut sessions = Vec::new();
            for candles in [calm, wild] {
                let (engine, dir) = engine();
                install_markers(&engine).await;
                draw(&engine, "h150", "BTCUSDT", DrawingBody::Hline { p: 150 }).await;
                draw(&engine, "h300", "BTCUSDT", DrawingBody::Hline { p: 300 }).await;
                open(&engine, candles, close_of(2), close_of(2));
                sessions.push((engine, dir));
            }
            let mut runs = Vec::new();
            for (engine, _) in &sessions {
                let mut run = Vec::new();
                let mut step = async |until: Option<Until>, n: u32| {
                    let got = engine.replay_step_until(until, n).await.unwrap();
                    run.push((
                        got.clone(),
                        engine.replay_state(Timeframe::M1, 0, 0).unwrap(),
                    ));
                    got
                };
                step(touch("h150"), 20).await;
                step(marker(vec![MarkerShape::Down]), 3).await;
                let at = step(None, 2).await.cut;
                let long = Command::Open {
                    time: at,
                    side: Side::Long,
                    stop: 100,
                    take: 400,
                };
                engine.replay_command(long).unwrap();
                step(marker(vec![]), 5).await;
                step(None, 3).await;
                // A peek at bar 25 would see the touch and the stop of the trade.
                let got = step(touch("h300"), 5).await;
                assert_eq!(got.cut, close_of(last), "the script ends at bar {last}");
                runs.push(run);
            }
            assert_eq!(runs[0], runs[1]);
        }

        /// 1 000 marker steps over 5 000 revealed bars. Run with
        /// `cargo test --release -p sandchart-engine -- --ignored perf_`.
        #[tokio::test(flavor = "multi_thread")]
        #[ignore]
        async fn perf_marker_steps_over_5000_bars() {
            let (engine, _dir) = engine();
            install_markers(&engine).await;
            let candles: Vec<Candle> = (0..6_100).map(|i| candle(i, 100, 105, 95, 100)).collect();
            open(&engine, candles, close_of(5_000), close_of(5_000));
            let t = std::time::Instant::now();
            let got = engine
                .replay_step_until(marker(vec![MarkerShape::Down]), 1_000)
                .await
                .unwrap();
            let took = t.elapsed();
            assert_eq!(got, outcome(close_of(6_000), 1_000, Stopped::MaxBars));
            assert!(took.as_secs_f64() < 2.0, "1 000 marker steps took {took:?}");
        }
    }
}
