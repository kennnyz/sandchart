//! `sandchart-mcp --replay-agent` (ADR 0009): a server with the session tools only, in
//! which an agent trades one replay bar by bar.
//!
//! Every answer is built from the session's revealed bars: the summary, the indicator
//! values (over the revealed base bars, also after catching up) and the drawing levels at
//! the cut. The tools that read the whole cache do not exist here. After every change the
//! session is published to the store, where the app can watch it. Every session result
//! passes through [`ReplayAgent::reply`], which hides the pair, times and real prices of an
//! anonymized session from engine errors as well. `replay_indicators` does not: it lists the
//! installed modules, the owner's own data and nothing of the session, and scanning it would
//! only withhold a module whose id happens to name the pair.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use sandchart_core::agent::Round;
use sandchart_core::agent::{Anon, MAX_SUMMARY_BARS, bar_summary};
use sandchart_core::marks::{MarkBody, MarksView, ParamValue as MarkParam, Shape, one_tick_apart};
use sandchart_core::position::Side;
use sandchart_core::replay::{Command, ExitReason, legacy_account};
use sandchart_core::{Anchor, JS_SAFE_MAX};
use sandchart_core::{Instrument, Timeframe};
use sandchart_engine::{
    Engine, EngineError, MAX_STEP_UNTIL, PAGE, REPLAY_CONTEXT, ReplayState, Until, host_params,
};
use serde_json::{Value, json};

use sandchart_indicators::{Pane, ParamValue as HostParam};

use crate::agent_wire::{
    BeginInput, DrawInput, DrawKind, EditInput, IdInput, IndicatorOnInput, NO_TRADE, NoteInput,
    OpenInput, PRESET_SHORTS_REFUSED, PointInput, PriceInput, SHORTS_REFUSED, SaveInput, SideInput,
    StatusInput, StepInput, UntilInput, View, active_indicator, aligned, check_levels,
    command_stood, engine_message, mark_message, parse_index, rounding, step_failed, stopped_name,
};
use crate::{
    Sandchart, ToolResult, capped, check_name, check_scale, indicator_json, indicator_params, ok,
    timeframe, write_replay,
};

/// The tools of the replay agent mode, sorted.
pub const AGENT_TOOLS: [&str; 14] = [
    "replay_begin",
    "replay_close_trade",
    "replay_draw",
    "replay_edit_trade",
    "replay_end",
    "replay_erase",
    "replay_indicator_off",
    "replay_indicator_on",
    "replay_indicators",
    "replay_note",
    "replay_open_trade",
    "replay_save",
    "replay_status",
    "replay_step",
];

/// Most chart pages `replay_begin` walks back through to store the span (1000 bars each).
const MAX_BEGIN_PAGES: usize = 60;
/// Most indicators one `replay_status` computes.
const MAX_STATUS_INDICATORS: usize = 5;
/// Most closed trades one `replay_status` lists.
const MAX_STATUS_TRADES: usize = 20;
/// Length of a calendar-month bar when judging how far back the context reaches.
const MONTH_MS: i64 = 31 * 24 * 60 * 60 * 1000;

const NO_SESSION: &str = "no replay session is running; replay_begin starts one";

macro_rules! instructions {
    ($begin:literal) => {
        concat!(
            "You trade one replay of past market data, bar by bar. ",
            $begin,
            " replay_step reveals more; replay_open_trade, replay_edit_trade and replay_close_trade trade at the last revealed close; \
replay_status shows the last bars, indicators and drawing levels; replay_end finishes. \
Results are in R (the trade's gain over its initial risk). In an anonymized session prices \
are index values where the session's first price is 100.0000 (send them as strings like \
\"98.5000\") and bars are labelled by number. Trades are longs (buy) only unless the session \
allows shorts. Nothing here can see bars that are not revealed yet. You can mark levels, trend \
lines and zones, leave notes and switch indicators on; whoever watches the session sees them. \
Mark prices as levels instead of quoting numbers in notes."
        )
    };
}

const INSTRUCTIONS: &str = instructions!(
    "replay_begin starts it (you choose the pair and the start) and reveals the bars before \
     the start;"
);

const PRESET_INSTRUCTIONS: &str = instructions!(
    "The session is already chosen: call replay_begin with no arguments; it reveals the bars \
     before the start;"
);

/// The refusal of session arguments when the owner preset the session.
pub const PRESET_ONLY: &str =
    "this server's session is preset by its owner; call replay_begin with no arguments";

/// The refusal of a second begin of a preset session: replaying the same bars again would
/// be trading with hindsight.
const PRESET_PLAYED: &str =
    "this server's preset session has been played; start the server again for a new one";

/// A session the owner fixed on the command line (`--pair`, `--base`, `--start`): the agent
/// begins it without naming it, so an anonymized one never learns the pair or the dates.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub source: String,
    pub symbol: String,
    pub base: Timeframe,
    pub start: i64,
    pub anonymize: bool,
    pub allow_short: bool,
}

impl Preset {
    /// Checks the flags' values: `pair` as `<source>/<symbol>`, a timeframe code and a
    /// start in Unix milliseconds. The pair and the start bar are checked at the begin.
    pub fn parse(
        pair: &str,
        base: &str,
        start: &str,
        anonymize: bool,
        allow_short: bool,
    ) -> Result<Preset, String> {
        let shape =
            || format!("--pair must be <source>/<symbol>, e.g. binance/BTCUSDT, not {pair:?}");
        let (source, symbol) = pair.split_once('/').ok_or_else(shape)?;
        if symbol.contains('/') {
            return Err(shape());
        }
        check_name("the source of --pair", source)?;
        check_name("the symbol of --pair", symbol)?;
        let bad_start = || format!("--start must be a time in Unix milliseconds, not {start:?}");
        if start.is_empty() || !start.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad_start());
        }
        let start = start.parse().map_err(|_| bad_start())?;
        Ok(Preset {
            source: source.to_owned(),
            symbol: symbol.to_owned(),
            base: timeframe(base)?,
            start,
            anonymize,
            allow_short,
        })
    }

    /// The session an agent asks for, with the defaults; a missing field is refused as
    /// the JSON parser would.
    fn of_input(p: BeginInput) -> Result<Preset, String> {
        let missing = |f: &str| format!("missing field `{f}`");
        Ok(Preset {
            source: p.source.unwrap_or_else(|| crate::wire::BINANCE.to_owned()),
            symbol: p.symbol.ok_or_else(|| missing("symbol"))?,
            base: timeframe(&p.base.ok_or_else(|| missing("base"))?)?,
            start: p.start.ok_or_else(|| missing("start"))?,
            anonymize: p.anonymize.unwrap_or(true),
            allow_short: p.allow_short.unwrap_or(false),
        })
    }
}

/// The open session of this process.
struct Session {
    id: String,
    instrument: Instrument,
    view: View,
    allow_short: bool,
    /// Preset by the owner: the agent cannot begin it any other way.
    preset: bool,
    /// Per timeframe, the last bar the previous `replay_status` of it showed: its index and
    /// whether it was still forming (then `newOnly` shows it again, as it changed).
    seen: std::sync::Mutex<HashMap<Timeframe, (i64, bool)>>,
}

/// Why the span of a session could not be stored.
enum SpanFail {
    /// It needs more pages than [`MAX_BEGIN_PAGES`].
    TooLong(String),
    /// A page could not be loaded.
    Load(String),
}

/// Why a tool failed: a sentence of ours, or an engine error that [`engine_message`]
/// words for the session.
enum Fail {
    Said(String),
    Engine(EngineError),
}

impl From<String> for Fail {
    fn from(s: String) -> Fail {
        Fail::Said(s)
    }
}

impl From<&str> for Fail {
    fn from(s: &str) -> Fail {
        Fail::Said(s.to_owned())
    }
}

impl From<EngineError> for Fail {
    fn from(e: EngineError) -> Fail {
        Fail::Engine(e)
    }
}

type Answer = Result<Value, Fail>;

/// What [`ReplayAgent::reply`] needs of the session an answer belongs to.
struct Shown {
    anon: bool,
    symbol: String,
}

impl Session {
    fn shown(&self) -> Shown {
        Shown {
            anon: self.view.anon.is_some(),
            symbol: self.instrument.id.symbol.clone(),
        }
    }
}

#[derive(Clone)]
pub struct ReplayAgent {
    /// The pair lookup and the chart paging of the full server, reused.
    charts: Sandchart,
    engine: Arc<Engine>,
    /// Held for the whole of every tool call, so calls never interleave.
    session: Arc<tokio::sync::Mutex<Option<Session>>>,
    /// Sessions begun by this server, for the session id.
    begun: Arc<AtomicU64>,
    /// The session the owner fixed, if any; `replay_begin` then takes no arguments.
    preset: Option<Preset>,
    /// The preset session was started in the engine: it is played once per process.
    played: Arc<AtomicBool>,
    tool_router: ToolRouter<Self>,
}

impl ReplayAgent {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self::with_preset(engine, None)
    }

    /// A server whose session is `preset` by its owner, when given.
    pub fn with_preset(engine: Arc<Engine>, preset: Option<Preset>) -> Self {
        Self {
            charts: Sandchart::new(Arc::clone(&engine)),
            engine,
            session: Arc::default(),
            begun: Arc::default(),
            preset,
            played: Arc::default(),
            tool_router: Self::tool_router(),
        }
    }

    /// Ends the open session, if any: its row is marked ended and the engine leaves it.
    /// `main` calls it once the client is gone (it closed stdin, a budget cap, a crash), so
    /// a session not ended with `replay_end` does not stay active.
    pub async fn shutdown(&self) -> Result<(), String> {
        let mut guard = self.session.lock().await;
        let Some(s) = guard.take() else {
            return Ok(());
        };
        let ended = self.engine.agent_end(&s.id).await;
        self.engine.replay_exit();
        ended.map_err(crate::err)
    }

    /// Every tool result passes here. An engine error is worded for the session; an
    /// anonymized answer that names the pair is withheld (it would be a bug).
    fn reply(shown: Option<&Shown>, r: Answer) -> ToolResult {
        let anon = shown.is_some_and(|s| s.anon);
        match r {
            Ok(v) => {
                if let Some(s) = shown.filter(|s| s.anon) {
                    // The agent's own input echoed back is left out of the scan: withholding
                    // an answer for it would tell the agent whether its guess was the pair.
                    let text = without_echoed_input(&v).to_string().to_ascii_lowercase();
                    if text.contains(&s.symbol.to_ascii_lowercase()) {
                        return Err("the answer was withheld because it named the pair".into());
                    }
                }
                ok(v)
            }
            Err(Fail::Said(m)) => Err(m),
            Err(Fail::Engine(e)) => Err(engine_message(&e, anon)),
        }
    }

    /// The session's state with the last `last` revealed bars of `tf` (none for 0).
    fn snapshot(&self, tf: Timeframe, last: usize) -> Result<(ReplayState, i64), Fail> {
        let head = self.engine.replay_state(tf, u32::MAX, 0)?;
        let from = (head.current + 1).saturating_sub(last.max(1) as u32);
        let mut st = self.engine.replay_state(tf, from, 0)?;
        let close = st
            .bars
            .last()
            .map(|c| c.close)
            .ok_or("the replay has no bar")?;
        if last == 0 {
            st.bars.clear();
        }
        Ok((st, close))
    }

    fn state(&self, s: &Session) -> Answer {
        let (st, close) = self.snapshot(s.view.base, 0)?;
        Ok(s.view.state(&st, close))
    }

    async fn publish(&self, s: &Session) -> Result<(), Fail> {
        let anon = s.view.anon.is_some();
        Ok(self
            .engine
            .agent_publish(&s.id, anon, s.allow_short)
            .await?)
    }

    /// [`ReplayAgent::publish`] after a trade command that stood: a failure says that the
    /// change stands, so the agent does not send it again.
    async fn publish_stood(&self, s: &Session) -> Result<(), Fail> {
        let anon = s.view.anon.is_some();
        self.engine
            .agent_publish(&s.id, anon, s.allow_short)
            .await
            .map_err(|e| Fail::Said(command_stood(&e, anon)))
    }

    /// Stores the pair's base candles from before `start` to now, walking back from the
    /// newest page, so the session reads newer candles from the cache.
    async fn store_span(
        &self,
        inst: &Instrument,
        base: Timeframe,
        start: i64,
    ) -> Result<(), SpanFail> {
        let bar = base.fixed_ms().unwrap_or(MONTH_MS);
        let reach = start.saturating_sub(bar.saturating_mul(REPLAY_CONTEXT as i64));
        let f = self
            .charts
            .fetch_pages(
                &inst.id,
                base,
                usize::MAX,
                None,
                Some(reach),
                MAX_BEGIN_PAGES,
            )
            .await
            .map_err(SpanFail::Load)?;
        let oldest = f.candles.first().map_or(i64::MAX, |c| c.open_time);
        if oldest <= start || f.at_history_start {
            return Ok(());
        }
        Err(match f.warning {
            Some(w) => SpanFail::Load(format!(
                "the bars back to the start could not be loaded: {w}"
            )),
            None => SpanFail::TooLong(format!(
                "a replay stores at most {} {} bars from its start to now; the earliest \
                 start that fits is {oldest}",
                MAX_BEGIN_PAGES * usize::from(PAGE),
                base.code()
            )),
        })
    }

    /// The session the call asks for: the preset (the call must name nothing), else the
    /// call's own; and whether begin errors must hide the pair and the start.
    fn plan(&self, p: BeginInput) -> Result<(Preset, bool), String> {
        match &self.preset {
            Some(_) if p.any() => Err(PRESET_ONLY.into()),
            Some(preset) => Ok((preset.clone(), preset.anonymize)),
            None => Ok((Preset::of_input(p)?, false)),
        }
    }

    async fn begin(&self, slot: &mut Option<Session>, p: BeginInput) -> Answer {
        if slot.is_some() {
            return Err("a replay session is already running; replay_end ends it first".into());
        }
        let (p, hide) = self.plan(p)?;
        if self.preset.is_some() && self.played.load(Ordering::SeqCst) {
            return Err(PRESET_PLAYED.into());
        }
        // A preset anonymized session's refusals name neither its pair nor its start; the
        // owner reads the detail on stderr.
        let refuse = |what: &str, detail: String| -> Fail {
            if !hide {
                return Fail::Said(detail);
            }
            eprintln!("sandchart-mcp: the preset session cannot start: {detail}");
            Fail::Said(format!("the preset session cannot start: {what}"))
        };
        // Calendar-month bars show month lengths, which date an anonymized span.
        if p.anonymize && p.base.fixed_ms().is_none() {
            return Err(refuse(
                "an anonymized session cannot step monthly bars",
                MONTHLY_REFUSED.into(),
            ));
        }
        let base = p.base;
        let inst = self
            .charts
            .instrument(&p.source, &p.symbol)
            .await
            .map_err(|e| refuse("its pair is unknown", e))?;
        self.store_span(&inst, base, p.start)
            .await
            .map_err(|e| match e {
                SpanFail::TooLong(d) => refuse("its span is longer than this server loads", d),
                SpanFail::Load(d) => refuse("its candles could not be loaded", d),
            })?;
        let st = match self.engine.replay_start(&inst.id, base, p.start).await {
            Ok(_) => {
                // From here on the agent may have seen the preset session's bars.
                if self.preset.is_some() {
                    self.played.store(true, Ordering::SeqCst);
                }
                // The legacy balance and no fee, so R comes out as before orders.
                let account = legacy_account(inst.price_scale);
                let set = self.engine.replay_set_account(account);
                match set.and_then(|()| self.engine.replay_state(base, 0, 0)) {
                    Ok(st) => st,
                    Err(e) => {
                        self.engine.replay_exit();
                        return Err(match hide {
                            false => e.into(),
                            true => refuse("its candles could not be loaded", e.to_string()),
                        });
                    }
                }
            }
            Err(e) if !hide => return Err(e.into()),
            Err(e) => {
                let detail = e.to_string();
                let not_a_bar = matches!(&e, EngineError::Replay(m) if m.starts_with("no cached"));
                return Err(match not_a_bar {
                    true => refuse("its start is not a stored bar of its timeframe", detail),
                    false => refuse("its candles could not be loaded", detail),
                });
            }
        };
        let opened = match self.open(inst, base, &st, p.anonymize, p.allow_short) {
            Ok(s) => self.state(&s).map(|state| (s, state)),
            Err(e) => Err(e.into()),
        };
        let published = match opened {
            Ok((s, state)) => self.publish(&s).await.map(|()| (s, state)),
            Err(e) => Err(e),
        };
        let (session, state) = match published {
            Ok(v) => v,
            Err(e) => {
                self.engine.replay_exit();
                return Err(match (hide, e) {
                    (false, e) => e,
                    (true, Fail::Said(m)) => refuse("its candles could not be loaded", m),
                    (true, Fail::Engine(e)) => {
                        refuse("its candles could not be loaded", e.to_string())
                    }
                });
            }
        };
        let mut out = json!({
            "base": base.code(),
            "anonymized": p.anonymize,
            "allowShort": p.allow_short,
            "state": state,
        });
        // The id holds the clock at the start, which dates an anonymized session that
        // replays recent bars; the agent needs no id, as a process runs one session.
        if !p.anonymize {
            out["sessionId"] = session.id.clone().into();
            out["instrument"] = crate::wire::instrument(&session.instrument);
        }
        *slot = Some(session);
        Ok(out)
    }

    /// The session just started: its id and, when anonymized, its index from the close
    /// of the bar at the start and the mean volume of the bars revealed with it.
    fn open(
        &self,
        instrument: Instrument,
        base: Timeframe,
        st: &ReplayState,
        anonymize: bool,
        allow_short: bool,
    ) -> Result<Session, String> {
        let anon = match (anonymize, st.bars.last()) {
            (false, _) => None,
            (true, None) => return Err("the replay has no bar".into()),
            (true, Some(last)) => {
                let sum: i128 = st.bars.iter().map(|c| i128::from(c.volume)).sum();
                let mean = (sum / st.bars.len() as i128).max(1);
                let mean = i64::try_from(mean).unwrap_or(i64::MAX);
                Some(Anon::new(last.close, st.cut, base, mean)?)
            }
        };
        let n = self.begun.fetch_add(1, Ordering::Relaxed);
        Ok(Session {
            id: format!("{:x}-{:x}-{n:x}", std::process::id(), self.engine.now_ms()),
            view: View {
                anon,
                base,
                price_scale: instrument.price_scale,
            },
            instrument,
            allow_short,
            preset: self.preset.is_some(),
            seen: Default::default(),
        })
    }

    async fn step(&self, s: &Session, p: StepInput) -> Answer {
        let max = capped("bars", p.bars, 1, MAX_STEP_UNTIL)? as u32;
        let until = match p.until {
            None => None,
            Some(UntilInput::Marker(m)) => {
                let (meta, params) = indicator_params(&self.engine, &m.module, m.params).await?;
                Some(Until::Marker {
                    module: meta.id,
                    params,
                    shapes: m
                        .shapes
                        .unwrap_or_default()
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                    // On the bars replay_status computes its markers over.
                    anon: s.view.anon,
                })
            }
            Some(UntilInput::Touch(t)) => Some(Until::Touch { drawing: t.drawing }),
        };
        let before = self
            .engine
            .replay_state(s.view.base, u32::MAX, u32::MAX)?
            .cut;
        let outcome = self.engine.replay_step_until(until, max).await;
        // Published even after a failure: the cut may have moved before it.
        let published = self.publish(s).await;
        let failed = match (outcome, published) {
            (Ok(o), Ok(())) => Ok(o),
            (Err(e), _) | (Ok(_), Err(Fail::Engine(e))) => Err(e),
            (Ok(_), Err(Fail::Said(m))) => return Err(m.into()),
        };
        let o = match failed {
            Ok(o) => o,
            Err(e) => {
                let now = self
                    .engine
                    .replay_state(s.view.base, u32::MAX, u32::MAX)?
                    .cut;
                return Err(step_failed(&e, s.view.anon.is_some(), now != before).into());
            }
        };
        let (st, close) = self.snapshot(s.view.base, 0)?;
        let mut out = json!({
            "stopped": stopped_name(o.stopped),
            "bars": o.bars,
            "newerError": st.newer_error.as_deref().map(|e| s.view.newer_error(e)),
            "state": s.view.state(&st, close),
        });
        if let Some(c) = &o.candidate {
            out["candidate"] = s.view.candidate(c);
        }
        Ok(out)
    }

    /// Prices must be in the session's terms: index strings when anonymized, else ticks at
    /// the pair's priceScale.
    fn check_price_scale(&self, s: &Session, scale: Option<u8>) -> Result<(), String> {
        match (s.view.anon, scale) {
            (Some(_), None) => Ok(()),
            (Some(_), Some(_)) => Err(
                "priceScale is not used in an anonymized session: prices are index values".into(),
            ),
            (None, Some(scale)) => check_scale(&s.instrument, scale),
            (None, None) => Err(format!(
                "priceScale is required with ticks: the pair's is {}",
                s.instrument.price_scale
            )),
        }
    }

    async fn open_trade(&self, s: &Session, p: OpenInput) -> Answer {
        let side = match p.side {
            SideInput::Buy => Side::Long,
            SideInput::Sell if s.allow_short => Side::Short,
            SideInput::Sell if s.preset => return Err(PRESET_SHORTS_REFUSED.into()),
            SideInput::Sell => return Err(SHORTS_REFUSED.into()),
        };
        self.check_price_scale(s, p.price_scale)?;
        let stop = s.view.ticks("stop", &p.stop, rounding(side, true))?;
        let take = s.view.ticks("take", &p.take, rounding(side, false))?;
        let (st, close) = self.snapshot(s.view.base, 0)?;
        if st
            .trades
            .last()
            .is_some_and(|t| t.reason == ExitReason::Open)
        {
            // The engine refuses it as well; checked first so the levels are not judged.
            return Err(crate::agent_wire::TRADE_OPEN.into());
        }
        check_levels(&s.view, side, close, stop, take)?;
        self.engine.replay_command(Command::Open {
            time: st.cut,
            side,
            stop,
            take,
        })?;
        self.publish_stood(s).await?;
        self.applied(s, stop, take)
    }

    async fn edit_trade(&self, s: &Session, p: EditInput) -> Answer {
        if p.stop.is_none() && p.take.is_none() {
            return Err("replay_edit_trade needs a stop, a take or both".into());
        }
        self.check_price_scale(s, p.price_scale)?;
        let (st, close) = self.snapshot(s.view.base, 0)?;
        let Some(t) = st.trades.last().filter(|t| t.reason == ExitReason::Open) else {
            return Err(NO_TRADE.into());
        };
        let given = |what: &str, v: &Option<_>, is_stop: bool| -> Result<Option<i64>, String> {
            v.as_ref()
                .map(|v| s.view.ticks(what, v, rounding(t.side, is_stop)))
                .transpose()
        };
        let stop = given("stop", &p.stop, true)?;
        let take = given("take", &p.take, false)?;
        // An agent's trade always has a take: it opens with one.
        let new_take = take.or(t.take).ok_or("the open trade has no take")?;
        let new_stop = stop.unwrap_or(t.stop);
        check_levels(&s.view, t.side, close, new_stop, new_take)?;
        self.engine.replay_command(Command::Edit {
            time: st.cut,
            stop,
            take,
        })?;
        self.publish_stood(s).await?;
        self.applied(s, new_stop, new_take)
    }

    fn applied(&self, s: &Session, stop: i64, take: i64) -> Answer {
        let mut applied = serde_json::Map::new();
        s.view.put_price(&mut applied, "stop", Some(stop));
        s.view.put_price(&mut applied, "take", Some(take));
        Ok(json!({ "applied": applied, "state": self.state(s)? }))
    }

    async fn close_trade(&self, s: &Session) -> Answer {
        let cut = self
            .engine
            .replay_state(s.view.base, u32::MAX, u32::MAX)?
            .cut;
        self.engine.replay_command(Command::Close { time: cut })?;
        self.publish_stood(s).await?;
        Ok(json!({ "state": self.state(s)? }))
    }

    /// The status answer, and the timeframe, index and forming flag of the newest bar it
    /// shows, which the handler stores as the session's last look of that timeframe only
    /// once the answer was delivered.
    async fn status(&self, s: &Session, p: StatusInput) -> Result<(Value, Look), Fail> {
        let n = capped("lastBars", p.last_bars, 30, MAX_SUMMARY_BARS as u32)?;
        let specs = p.indicators.unwrap_or_default();
        if specs.len() > MAX_STATUS_INDICATORS {
            return Err(format!(
                "at most {MAX_STATUS_INDICATORS} indicators, not {}",
                specs.len()
            )
            .into());
        }
        let tf = match &p.timeframe {
            None => s.view.base,
            Some(code) => timeframe(code)?,
        };
        let anon = s.view.anon.is_some();
        // Calendar months would date an anonymized session by their lengths.
        if anon && tf.fixed_ms().is_none() {
            return Err(TF_REFUSED.into());
        }
        // A timeframe the base does not build (a lower one too): the engine's words, or one
        // fixed text when anonymized.
        let head = self
            .engine
            .replay_state(tf, u32::MAX, u32::MAX)
            .map_err(|e| match anon {
                true => Fail::Said(TF_REFUSED.into()),
                false => Fail::Engine(e),
            })?;
        let active = head.marks.indicators;
        if active.len() + specs.len() > MAX_STATUS_INDICATORS {
            return Err(format!(
                "at most {MAX_STATUS_INDICATORS} indicators in one answer: {} are on, {} were \
                 asked for",
                active.len(),
                specs.len()
            )
            .into());
        }
        let mut resolved = Vec::new();
        for spec in specs {
            resolved.push(indicator_params(&self.engine, &spec.module, spec.params).await?);
        }
        // With newOnly, the bars after the last one the previous status showed.
        let current = i64::from(head.current);
        let seen = lock_seen(s).get(&tf).copied();
        let (shown, omitted) = match (p.new_only.unwrap_or(false), seen) {
            (true, Some((at, forming))) => {
                let new = usize::try_from(current - at + i64::from(forming)).unwrap_or(0);
                (new.min(n), new.saturating_sub(n))
            }
            _ => (n, 0),
        };
        let (st, close) = self.snapshot(tf, shown)?;
        let (scale, qty) = (s.instrument.price_scale, s.instrument.qty_scale);
        let summary = bar_summary(&st.bars, shown, scale, qty, s.view.anon.as_ref());
        let times: Vec<i64> = st.bars.iter().map(|c| c.open_time).collect();
        let mut bars: Vec<Value> = summary.iter().map(|b| json!(b)).collect();
        // The last bar of a higher timeframe may still be forming.
        if st.partial
            && let Some(last) = bars.last_mut()
        {
            last["partial"] = true.into();
        }
        let mut indicators = Vec::new();
        let mut asked: Vec<String> = Vec::new();
        for (meta, params) in resolved {
            let (at, computed) = self
                .engine
                .replay_indicator_at(tf, &meta.id, params, times.len(), s.view.anon)
                .await?;
            aligned(&meta.id, &at, &times, &computed)?;
            let (entry, values) = s.view.indicator(&meta, &times, computed);
            indicators.push(entry);
            // A module asked for again is keyed `<id>#2`, `<id>#3`, in the order asked.
            asked.push(meta.id.clone());
            let key = match asked.iter().filter(|m| **m == meta.id).count() {
                1 => meta.id.clone(),
                k => format!("{}#{k}", meta.id),
            };
            for (series, per_bar) in values {
                for (bar, v) in bars.iter_mut().zip(per_bar) {
                    bar["ind"][&key][&series] = v;
                }
            }
        }
        // The session's own indicators, keyed by their id, on the same (index) bars. One that
        // fails is shown with a notice and nothing in `ind`; the status still answers.
        let mut listed = Vec::new();
        for i in &active {
            let mut entry = active_indicator(i);
            match self.active_values(s, tf, i, &times).await {
                Ok(values) => {
                    for (series, per_bar) in values {
                        for (bar, v) in bars.iter_mut().zip(per_bar) {
                            bar["ind"][&i.id][&series] = v;
                        }
                    }
                }
                Err(e) => {
                    let detail = match e {
                        Fail::Said(m) => m,
                        Fail::Engine(e) => e.to_string(),
                    };
                    eprintln!(
                        "sandchart-mcp: indicator {} could not be computed: {detail}",
                        i.id
                    );
                    entry["error"] = ACTIVE_FAILED.into();
                }
            }
            listed.push(entry);
        }
        let drawings: Vec<Value> = st
            .marks
            .drawings
            .iter()
            .map(|d| s.view.drawing(d, st.cut))
            .collect();
        let trades: Vec<Value> = closed_trades(&st).map(|t| s.view.trade(t)).collect();
        let levels: Vec<Value> = self
            .engine
            .replay_drawing_levels()
            .await?
            .iter()
            .filter_map(|(id, level)| s.view.level(id, level, st.cut))
            .collect();
        let mut out = json!({
            "state": s.view.state(&st, close),
            "bars": bars,
            "indicators": indicators,
            "levels": levels,
            "drawings": drawings,
            "activeIndicators": listed,
            "trades": trades,
        });
        if omitted > 0 {
            out["omittedBars"] = omitted.into();
        }
        Ok((out, (tf, current, st.partial)))
    }

    /// The values of the session's indicator `i` over the bars of `times` at `tf`.
    async fn active_values(
        &self,
        s: &Session,
        tf: Timeframe,
        i: &sandchart_core::marks::ViewIndicator,
        times: &[i64],
    ) -> Result<Vec<(String, Vec<Value>)>, Fail> {
        let params = host_params(&i.params);
        let (at, computed) = self
            .engine
            .replay_indicator_at(tf, &i.module, params, times.len(), s.view.anon)
            .await?;
        aligned(&i.module, &at, times, &computed)?;
        let meta = self.meta(&i.module).await?;
        Ok(s.view.indicator(&meta, times, computed).1)
    }

    /// The meta of an installed module.
    async fn meta(&self, module: &str) -> Result<sandchart_indicators::Meta, Fail> {
        let list = self.engine.indicators().await;
        list.indicators
            .iter()
            .find(|i| i.meta.id == module)
            .map(|i| i.meta.clone())
            .ok_or_else(|| Fail::Said(format!("no indicator {module:?}")))
    }

    /// Appends a mark at the cut and publishes the session; a refusal is worded for the
    /// session, and a publish that fails after the mark stood says that it stands.
    async fn mark(&self, s: &Session, body: MarkBody) -> Result<Option<String>, Fail> {
        let id = self
            .engine
            .replay_mark(body)
            .await
            .map_err(|e| Fail::Said(mark_message(&e, s.view.anon.is_some())))?;
        self.publish_stood(s).await?;
        Ok(id)
    }

    /// The session's marks at its cut.
    fn marks(&self, s: &Session) -> Result<(i64, MarksView), Fail> {
        let st = self.engine.replay_state(s.view.base, u32::MAX, u32::MAX)?;
        Ok((st.cut, st.marks))
    }

    /// A price the agent gave for a mark, rounded to the nearest tick. Ticks outside
    /// ±(2^53 - 1) are refused here, as the engine words it for a level, so that a point's
    /// price is not taken for its bar.
    fn mark_price(&self, s: &Session, what: &str, p: &PriceInput) -> Result<i64, Fail> {
        let t = s.view.ticks(what, p, Round::Nearest)?;
        if t.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() {
            return Err(format!("price {t} is outside ±(2^53 - 1)").into());
        }
        Ok(t)
    }

    fn point(&self, s: &Session, what: &str, p: &PointInput) -> Result<Anchor, Fail> {
        let p_ticks = self.mark_price(s, what, &p.price)?;
        Ok(Anchor {
            t: s.view.bar_open(p.bar)?,
            p: p_ticks,
        })
    }

    async fn draw(&self, s: &Session, p: DrawInput) -> Answer {
        self.check_price_scale(s, p.price_scale)?;
        let extend = p.extend.unwrap_or(true);
        let shape = match (p.kind, &p.price, &p.from, &p.to) {
            (DrawKind::Level, Some(price), None, None) if p.extend.is_none() => Shape::Level {
                p: self.mark_price(s, "price", price)?,
            },
            (DrawKind::Level, ..) => {
                return Err("a level takes a price, and no from, to or extend".into());
            }
            (kind, None, Some(from), Some(to)) => {
                let (mut a, mut b) = (self.point(s, "from", from)?, self.point(s, "to", to)?);
                match kind {
                    DrawKind::Trend => Shape::Trend {
                        a,
                        b,
                        extend_right: extend,
                    },
                    _ => {
                        (a.p, b.p) = zone_edges(&from.price, &to.price, a.p, b.p)?;
                        Shape::Zone {
                            a,
                            b,
                            extend_right: extend,
                        }
                    }
                }
            }
            (DrawKind::Trend, ..) => return Err("a trend takes from and to, and no price".into()),
            (DrawKind::Zone, ..) => return Err("a zone takes from and to, and no price".into()),
        };
        let body = MarkBody::Draw {
            id: String::new(),
            shape,
            label: p.label,
        };
        let id = self.mark(s, body).await?.unwrap_or_default();
        let (cut, view) = self.marks(s)?;
        let drawing = view
            .drawings
            .iter()
            .find(|d| d.id == id)
            .map_or(Value::Null, |d| s.view.drawing(d, cut));
        Ok(json!({ "id": id, "drawing": drawing }))
    }

    async fn erase(&self, s: &Session, p: IdInput) -> Answer {
        self.mark(s, MarkBody::Erase { id: p.id }).await?;
        let (cut, view) = self.marks(s)?;
        let drawings: Vec<Value> = view
            .drawings
            .iter()
            .map(|d| s.view.drawing(d, cut))
            .collect();
        Ok(json!({ "drawings": drawings }))
    }

    async fn note(&self, s: &Session, p: NoteInput) -> Answer {
        self.mark(s, MarkBody::Note { text: p.text }).await?;
        let (cut, view) = self.marks(s)?;
        Ok(json!({ "ok": true, "bar": s.view.close_time(cut), "notes": view.notes.len() }))
    }

    async fn indicator_on(&self, s: &Session, p: IndicatorOnInput) -> Answer {
        let (meta, params) = indicator_params(&self.engine, &p.module, p.params).await?;
        let body = MarkBody::IndicatorOn {
            id: String::new(),
            module: meta.id,
            params: params
                .into_iter()
                .map(|(k, v)| (k, core_param(v)))
                .collect(),
        };
        let id = self.mark(s, body).await?.unwrap_or_default();
        let (_, view) = self.marks(s)?;
        let active: Vec<Value> = view.indicators.iter().map(active_indicator).collect();
        Ok(json!({ "id": id, "active": active }))
    }

    async fn indicator_off(&self, s: &Session, p: IdInput) -> Answer {
        self.mark(s, MarkBody::IndicatorOff { id: p.id }).await?;
        let (_, view) = self.marks(s)?;
        let active: Vec<Value> = view.indicators.iter().map(active_indicator).collect();
        Ok(json!({ "active": active }))
    }

    /// Writes the session's file. An anonymized answer leaves out its size, which hints
    /// at the magnitude of the real prices.
    async fn save(&self, s: &Session, p: SaveInput) -> Answer {
        let bytes = self.engine.replay_export()?;
        let (path, n) = (p.path.clone(), bytes.len());
        tokio::task::spawn_blocking(move || write_replay(&path, &bytes))
            .await
            .map_err(crate::err)??;
        let mut out = json!({ "path": p.path });
        if s.view.anon.is_none() {
            out["bytes"] = n.into();
        }
        Ok(out)
    }

    async fn end(&self, slot: &mut Option<Session>) -> Answer {
        let s = slot.as_ref().ok_or(NO_SESSION)?;
        let (st, _) = self.snapshot(s.view.base, 0)?;
        self.engine.agent_end(&s.id).await?;
        self.engine.replay_exit();
        let trades: Vec<Value> = st.trades.iter().map(|t| s.view.trade(t)).collect();
        *slot = None;
        Ok(json!({ "trades": trades, "stats": crate::wire::stats(&st.stats) }))
    }
}

/// A copy of an answer without what the agent wrote itself or picked from the owner's own
/// data and gets back as it was: the `label` of every drawing (an object under `drawing` or
/// `drawings`), the `path` of a saved file, every `module` id, and the keys of the bars'
/// `ind` (module ids for the indicators asked for; their values stay). Everything else, the
/// bars' own labels too, is the server's.
fn without_echoed_input(v: &Value) -> Value {
    fn strip(v: &mut Value, in_drawing: bool) {
        match v {
            Value::Object(o) => {
                if in_drawing {
                    o.remove("label");
                }
                o.remove("module");
                if let Some(ind) = o.get_mut("ind") {
                    let values: Vec<Value> = match ind {
                        Value::Object(m) => m.values().cloned().collect(),
                        _ => Vec::new(),
                    };
                    *ind = Value::Array(values);
                }
                for (k, x) in o.iter_mut() {
                    strip(x, in_drawing || k == "drawing" || k == "drawings");
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| strip(x, in_drawing)),
            _ => {}
        }
    }
    let mut copy = v.clone();
    if let Some(o) = copy.as_object_mut() {
        o.remove("path");
    }
    strip(&mut copy, false);
    copy
}

/// The notice on a session indicator that could not be computed, the same in every session;
/// the detail goes to stderr.
const ACTIVE_FAILED: &str =
    "this indicator could not be computed; switch it off with replay_indicator_off";

/// The last look of a timeframe: the timeframe, the index of its newest bar shown and
/// whether that bar was still forming.
type Look = (Timeframe, i64, bool);

/// The refusal of a monthly base for an anonymized session.
const MONTHLY_REFUSED: &str =
    "an anonymized session cannot step monthly bars; use --no-anonymize or a shorter timeframe";

/// The refusal of a timeframe that cannot be built from the session's bars, when anonymized.
const TF_REFUSED: &str = "this timeframe cannot be built from the session's bars";

fn lock_seen(s: &Session) -> std::sync::MutexGuard<'_, HashMap<Timeframe, (i64, bool)>> {
    s.seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The prices of a zone's edges. Index prices that are equal are refused before they are
/// converted. Different ones that round to one tick (a small reference price) are kept one
/// tick apart, in their order, and then both at least one tick; edges that stayed apart are
/// kept as they are. So whether a zone is taken never depends on the price.
fn zone_edges(from: &PriceInput, to: &PriceInput, a: i64, b: i64) -> Result<(i64, i64), Fail> {
    let (PriceInput::Index(x), PriceInput::Index(y)) = (from, to) else {
        return Ok((a, b)); // ticks: the engine judges them as given
    };
    let (x, y) = (parse_index("from", x)?, parse_index("to", y)?);
    if x == y {
        return Err(ZONE_FLAT.into());
    }
    if a != b {
        return Ok((a, b));
    }
    Ok(one_tick_apart(a, x < y))
}

/// The engine's own refusal of a zone without height, given before any conversion.
const ZONE_FLAT: &str = "a zone needs two different prices";

/// A checked host parameter as a mark stores it.
fn core_param(v: HostParam) -> MarkParam {
    match v {
        HostParam::Int(i) => MarkParam::Int(i),
        HostParam::Float(f) => MarkParam::Float(f),
        HostParam::Boolean(b) => MarkParam::Bool(b),
        HostParam::Choice(c) => MarkParam::Choice(c),
    }
}

/// The last [`MAX_STATUS_TRADES`] closed trades of `st`, oldest first.
fn closed_trades(st: &ReplayState) -> impl Iterator<Item = &sandchart_core::replay::Trade> {
    let closed: Vec<_> = st.trades.iter().filter(|t| t.reason.is_closed()).collect();
    let skip = closed.len().saturating_sub(MAX_STATUS_TRADES);
    closed.into_iter().skip(skip)
}

/// Runs `f` on the open session, refusing when there is none, and replies for it.
macro_rules! with_session {
    ($self:ident, |$s:ident| $body:expr) => {{
        let guard = $self.session.lock().await;
        match guard.as_ref() {
            None => Err(NO_SESSION.to_owned()),
            Some($s) => {
                let shown = $s.shown();
                let r = $body.await;
                Self::reply(Some(&shown), r)
            }
        }
    }};
}

#[tool_router]
impl ReplayAgent {
    #[tool(
        description = "Starts the replay of a pair stepping the base timeframe from start \
                       (a bar's open time, Unix ms); that bar and up to 500 before it are \
                       revealed. One session at a time. When the session is preset, call it \
                       with no arguments.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_begin(&self, Parameters(p): Parameters<BeginInput>) -> ToolResult {
        let mut guard = self.session.lock().await;
        let r = self.begin(&mut guard, p).await;
        let shown = guard.as_ref().map(Session::shown);
        Self::reply(shown.as_ref(), r)
    }

    #[tool(
        description = "Reveals the next bars (default 1, at most 5000). With until it stops \
                       earlier at the first bar where an indicator marks or the price touches \
                       a drawing; it always stops when the open trade exits.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_step(&self, Parameters(p): Parameters<StepInput>) -> ToolResult {
        with_session!(self, |s| self.step(s, p))
    }

    #[tool(
        description = "Opens a trade with a stop and a take, filled at the close of the last \
                       revealed bar. From the next bar a stop or take fills at its level, or at \
                       the bar's open when the bar opens beyond it; a bar that touches both \
                       counts as the stop. Returns the levels as applied.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_open_trade(&self, Parameters(p): Parameters<OpenInput>) -> ToolResult {
        with_session!(self, |s| self.open_trade(s, p))
    }

    #[tool(
        description = "Moves the stop, the take or both of the open trade; they apply from \
                       the next bar.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_edit_trade(&self, Parameters(p): Parameters<EditInput>) -> ToolResult {
        with_session!(self, |s| self.edit_trade(s, p))
    }

    #[tool(
        description = "Closes the open trade at the last revealed close.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_close_trade(&self) -> ToolResult {
        with_session!(self, |s| self.close_trade(s))
    }

    #[tool(
        description = "The state, the last revealed bars (lastBars, at most 200) with up to 5 \
                       indicators (on index prices when anonymized, so last digits can differ \
                       from the chart), your drawings and the pair's lines. Ask for a higher \
                       timeframe for the bigger picture; its last bar is still forming.",
        annotations(read_only_hint = true)
    )]
    async fn replay_status(&self, Parameters(p): Parameters<StatusInput>) -> ToolResult {
        let guard = self.session.lock().await;
        let Some(s) = guard.as_ref() else {
            return Err(NO_SESSION.to_owned());
        };
        let shown = s.shown();
        let (answer, look) = match self.status(s, p).await {
            Ok((v, look)) => (Ok(v), Some(look)),
            Err(e) => (Err(e), None),
        };
        let r = Self::reply(Some(&shown), answer);
        // A look counts only once it reached the agent: not after an error, not withheld.
        if let (Ok(_), Some((tf, at, forming))) = (&r, look) {
            lock_seen(s).insert(tf, (at, forming));
        }
        r
    }

    #[tool(
        description = "Saves the session as a new .replay file at an absolute path the user \
                       named; the app opens it with the same results. The session goes on.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_save(&self, Parameters(p): Parameters<SaveInput>) -> ToolResult {
        with_session!(self, |s| self.save(s, p))
    }

    #[tool(
        description = "The indicators the session can switch on or compute: id, name, pane \
                       (price or own), parameters with their kind, default and range or \
                       choices, and output series.",
        annotations(read_only_hint = true)
    )]
    async fn replay_indicators(&self) -> ToolResult {
        let list = self.engine.indicators().await;
        let indicators: Vec<Value> = list
            .indicators
            .iter()
            .map(|i| {
                let mut v = indicator_json(i);
                let price = i.meta.series.iter().all(|s| s.pane == Pane::Price);
                v["pane"] = if price { "price" } else { "own" }.into();
                v
            })
            .collect();
        ok(json!({ "indicators": indicators }))
    }

    #[tool(
        description = "Switches an indicator on for the session: whoever watches sees it, and \
                       replay_status shows its values on every bar under the returned id. At \
                       most 5 at a time.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_indicator_on(&self, Parameters(p): Parameters<IndicatorOnInput>) -> ToolResult {
        with_session!(self, |s| self.indicator_on(s, p))
    }

    #[tool(
        description = "Switches off an indicator replay_indicator_on switched on.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_indicator_off(&self, Parameters(p): Parameters<IdInput>) -> ToolResult {
        with_session!(self, |s| self.indicator_off(s, p))
    }

    #[tool(
        description = "Draws a level (price), a trend line or a zone (from and to, each a \
                       revealed bar and a price) on the chart, with an optional label; at \
                       most 30 at a time. Returns its id and the drawing as applied.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_draw(&self, Parameters(p): Parameters<DrawInput>) -> ToolResult {
        with_session!(self, |s| self.draw(s, p))
    }

    #[tool(
        description = "Erases a drawing replay_draw made; returns the drawings left.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_erase(&self, Parameters(p): Parameters<IdInput>) -> ToolResult {
        with_session!(self, |s| self.erase(s, p))
    }

    #[tool(
        description = "Leave a short note on the current bar: what you see and why you act or \
                       wait. Mark prices as levels instead of quoting numbers.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_note(&self, Parameters(p): Parameters<NoteInput>) -> ToolResult {
        with_session!(self, |s| self.note(s, p))
    }

    #[tool(
        description = "Ends the session and returns its trades and statistics in R.",
        annotations(read_only_hint = false, destructive_hint = false)
    )]
    async fn replay_end(&self) -> ToolResult {
        let mut guard = self.session.lock().await;
        let shown = guard.as_ref().map(Session::shown);
        let r = self.end(&mut guard).await;
        Self::reply(shown.as_ref(), r)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for ReplayAgent {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "sandchart-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(match self.preset {
                Some(_) => PRESET_INSTRUCTIONS,
                None => INSTRUCTIONS,
            })
    }
}
