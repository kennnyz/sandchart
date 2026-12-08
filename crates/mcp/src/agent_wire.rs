//! Inputs and answers of the replay agent mode (ADR 0009): the pure shaping of what an
//! agent sends and gets, kept apart from the tool methods in `agent.rs`.
//!
//! An anonymized session (decision 8) shows prices as index values where the session's
//! first price is 100.0000, times as bar labels, and volumes relative to the context's
//! mean; it never names the pair. Without anonymization prices are ticks at the pair's
//! `priceScale` with a `<field>Decimal` next to each, and times are Unix milliseconds.

use sandchart_core::agent::{Anon, INDEX_SCALE, Round};
use sandchart_core::alert::Watch;
use sandchart_core::drawing::DrawingBody;
use sandchart_core::marks::{Shape, ViewDrawing, ViewIndicator};
use sandchart_core::position::Side;
use sandchart_core::replay::{ExitReason, Trade};
use sandchart_core::{JS_SAFE_MAX, Timeframe, format_scaled};
use sandchart_engine::{Candidate, Computed, EngineError, ReplayState, Stopped};
use sandchart_indicators::{MarkerShape, Meta, SeriesData};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::wire;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BeginInput {
    /// Data source; default: the exchange the app loads from. Leave every field out when
    /// the session is preset.
    pub source: Option<String>,
    /// Symbol of the pair, as the exchange spells it.
    pub symbol: Option<String>,
    /// The step timeframe: one of 1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1d 3d 1w 1M.
    pub base: Option<String>,
    /// Open time (Unix ms) of the first bar of the replay; it is revealed at once.
    pub start: Option<i64>,
    /// Hide the pair, the dates and the real prices; default true.
    pub anonymize: Option<bool>,
    /// Allow sell (short) trades in this session; default false.
    pub allow_short: Option<bool>,
}

impl BeginInput {
    /// Whether the call names any part of a session.
    pub fn any(&self) -> bool {
        self.source.is_some()
            || self.symbol.is_some()
            || self.base.is_some()
            || self.start.is_some()
            || self.anonymize.is_some()
            || self.allow_short.is_some()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepInput {
    /// Most bars to reveal, 1 to 5000; default 1. With `until`, the step stops earlier
    /// when the condition holds.
    pub bars: Option<u32>,
    /// Stop on the first new bar where this holds: {"marker":{"module":...}} or
    /// {"touch":{"drawing":id}}.
    pub until: Option<UntilInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum UntilInput {
    /// An indicator module puts a marker on the new bar.
    Marker(MarkerInput),
    /// The price reaches one of your drawings (a level, a trend line or a zone) or one of
    /// the owner's levels or trend lines on the new bar.
    Touch(TouchInput),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MarkerInput {
    /// Indicator module id, e.g. "builtin.setups".
    pub module: String,
    /// Parameter values by parameter id; missing ones take their default.
    pub params: Option<Map<String, Value>>,
    /// Marker shapes that count (up, down, dot); default any.
    pub shapes: Option<Vec<ShapeInput>>,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ShapeInput {
    Up,
    Down,
    Dot,
}

impl From<ShapeInput> for MarkerShape {
    fn from(s: ShapeInput) -> MarkerShape {
        match s {
            ShapeInput::Up => MarkerShape::Up,
            ShapeInput::Down => MarkerShape::Down,
            ShapeInput::Dot => MarkerShape::Dot,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TouchInput {
    /// The id of one of your drawings ("d1", ...: a level, a trend line or a zone) or of one
    /// of the owner's levels or trend lines, as replay_status lists them.
    pub drawing: String,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SideInput {
    Buy,
    Sell,
}

/// A price: an index value as a string ("98.5000") in an anonymized session, else integer
/// ticks at `priceScale`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PriceInput {
    Ticks(i64),
    Index(String),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenInput {
    /// buy (long) or sell (short; only when the session allows shorts).
    pub side: SideInput,
    /// Stop: an index string like "98.5000" when anonymized, else ticks.
    pub stop: PriceInput,
    /// Take profit: an index string like "103.0000" when anonymized, else ticks.
    pub take: PriceInput,
    /// The pair's priceScale; required with ticks, not given in an anonymized session.
    pub price_scale: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EditInput {
    /// New stop: an index string when anonymized, else ticks.
    pub stop: Option<PriceInput>,
    /// New take profit: an index string when anonymized, else ticks.
    pub take: Option<PriceInput>,
    /// The pair's priceScale; required with ticks, not given in an anonymized session.
    pub price_scale: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StatusInput {
    /// Revealed bars to show, newest last, 1 to 200; default 30.
    pub last_bars: Option<u32>,
    /// Up to 5 indicators computed over the revealed bars: {"module": id, "params": {...}}.
    pub indicators: Option<Vec<IndicatorSpec>>,
    /// Only the bars revealed since the last replay_status of this session (still at most
    /// lastBars); default false.
    pub new_only: Option<bool>,
    /// A timeframe that builds from the base, for the bigger picture; default the base. Its
    /// last bar may still be forming.
    pub timeframe: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndicatorSpec {
    /// Indicator module id, e.g. "builtin.ema".
    pub module: String,
    /// Parameter values by parameter id, e.g. {"period": 50}.
    pub params: Option<Map<String, Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaveInput {
    /// Absolute path of a new .replay file in an existing folder; never overwritten.
    pub path: String,
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DrawKind {
    Level,
    Trend,
    Zone,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PointInput {
    /// A revealed bar: its number when anonymized (0 is the bar at the start), else its open
    /// time in Unix ms.
    pub bar: i64,
    /// An index string like "98.5000" when anonymized, else ticks.
    pub price: PriceInput,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DrawInput {
    /// level, trend or zone.
    pub kind: DrawKind,
    /// The price of a level.
    pub price: Option<PriceInput>,
    /// The first point of a trend or a zone.
    pub from: Option<PointInput>,
    /// The second point of a trend or a zone.
    pub to: Option<PointInput>,
    /// A trend or a zone goes on to the right; default true.
    pub extend: Option<bool>,
    /// A short label, 1 to 40 bytes.
    pub label: Option<String>,
    /// The pair's priceScale; required with ticks, not given in an anonymized session.
    pub price_scale: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdInput {
    /// The id the tool that made it returned, e.g. "d3" or "i1".
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NoteInput {
    /// 1 to 500 bytes: what you see and why you act or wait.
    pub text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IndicatorOnInput {
    /// Indicator module id, as replay_indicators lists it, e.g. "builtin.ema".
    pub module: String,
    /// Parameter values by parameter id; missing ones take their default.
    pub params: Option<Map<String, Value>>,
}

/// The one refusal of a bar that is not revealed: the same in every session, so it says
/// nothing about the times or the prices of the pair.
pub const BAR_REFUSED: &str = "a bar must be one of the revealed bars";
/// Most bars away from the start an anonymized bar number may be: far past any session, and
/// small enough that its time stays inside ±(2^53 - 1) whatever the start.
const MAX_BAR_NUMBER: u64 = 1_000_000;

pub const SHORTS_REFUSED: &str =
    "this session takes longs only; replay_begin with allowShort to allow shorts";
pub const PRESET_SHORTS_REFUSED: &str =
    "this session takes longs only; its owner did not allow shorts";
pub const NO_TRADE: &str = "no trade is open; replay_open_trade opens one";
pub const TRADE_OPEN: &str = "a trade is already open; replay_close_trade closes it first";
const HIDDEN: &str = "the replay refused this request; the details are hidden in an \
                      anonymized session, and replay_status shows where the session is";
/// The refusal of an index level outside [`MIN_LEVEL`] ..= [`MAX_LEVEL`]. It is the same
/// whatever the session's reference price, so refusals cannot be used to search for it.
pub const LEVEL_RANGE: &str = "a level must be between 0.0001 and 100000.0000";
/// Lowest index level an agent may give, in index units: 0.0001.
const MIN_LEVEL: i64 = 1;
/// Highest index level an agent may give, in index units: 100000.0000.
const MAX_LEVEL: i64 = 1_000_000_000;
const NEWER_FAILED: &str = "newer bars could not be loaded; the next replay_step tries again";

/// Engine messages that name no time, price or pair, so they reach an anonymized agent
/// as they are.
const SAFE_PREFIXES: [&str; 17] = [
    "the replay has caught up with real time",
    "the replay changed while it",
    "a step can stop at a touch",
    "drawing ",
    "the line does not fit",
    // The rules of marks (`marks::check`): counts, lengths, ids and the agent's own names.
    "a session holds at most",
    "at most 30 drawings at a time",
    "at most 5 indicators at a time",
    "a new drawing gets the id",
    "a new indicator gets the id",
    "a label needs 1 to",
    "a note needs 1 to",
    "no drawing ",
    "no indicator ",
    "a trend line needs two points",
    "a zone needs two different prices",
    "parameter ",
];

/// A failed step for the agent: the engine's error worded for the session, and whether
/// the cut moved before it failed (bars were revealed, or the step stood but could not be
/// published).
pub fn step_failed(e: &EngineError, anon: bool, moved: bool) -> String {
    let m = engine_message(e, anon);
    match moved {
        true => format!("{m}; the session moved, and replay_status shows where it is"),
        false => m,
    }
}

/// A trade command that stood but could not be published, for the agent: the engine's
/// error worded for the session, and that the change stands, so it is not sent again.
pub fn command_stood(e: &EngineError, anon: bool) -> String {
    format!(
        "{}; the change stands, and replay_status shows where the session is",
        engine_message(e, anon)
    )
}

/// An indicator's kept bars must be the bars of the status answer, and each of its value
/// series must hold one value per bar, as `ind` reads them by position. The host already
/// checks one value per candle and the engine keeps one per kept bar; this holds it here too.
pub fn aligned(module: &str, at: &[i64], times: &[i64], computed: &Computed) -> Result<(), String> {
    // A band fills between two lines and has no values of its own: it comes empty.
    let lengths = computed.series.iter().all(|s| match &s.data {
        SeriesData::Values(v) => v.is_empty() || v.len() == times.len(),
        SeriesData::Markers(_) => true,
    });
    match at == times && lengths {
        true => Ok(()),
        false => Err(format!("{module} did not run over the revealed bars")),
    }
}

/// A refused mark for the agent: an anchor the engine finds off the revealed bars (its
/// message names the time) becomes [`BAR_REFUSED`] in every session; anything else as
/// [`engine_message`].
pub fn mark_message(e: &EngineError, anon: bool) -> String {
    let off_the_bars = |m: &str| {
        (m.starts_with("point a: ") || m.starts_with("point b: "))
            && (m.contains("is not the open time of a candle") || m.contains("closes at"))
    };
    match e {
        EngineError::Replay(m) if off_the_bars(m) => BAR_REFUSED.into(),
        _ => engine_message(e, anon),
    }
}

/// What the agent reads for an engine error. The simulation's trade rules become plain
/// advice; in an anonymized session anything else that may carry a time, a price or the
/// pair is replaced by a notice.
pub fn engine_message(e: &EngineError, anon: bool) -> String {
    let msg = e.to_string();
    let rule = msg
        .strip_prefix("command ")
        .and_then(|r| r.split_once(": "))
        .map(|(_, r)| r);
    match rule {
        Some(r) if r.starts_with("no open trade") => return NO_TRADE.into(),
        Some("a trade is already open") => return TRADE_OPEN.into(),
        _ => {}
    }
    if !anon {
        return msg;
    }
    match e {
        EngineError::Replay(m) if SAFE_PREFIXES.iter().any(|p| m.starts_with(p)) => msg,
        _ => HIDDEN.into(),
    }
}

/// An index value with up to four decimals, e.g. "98.5" or "98.5000", parsed exactly.
pub fn parse_index(what: &str, s: &str) -> Result<i64, String> {
    let bad = || {
        format!(
            "{what} must be an index value with at most 4 decimals, like \"98.5000\", not {s:?}"
        )
    };
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    if int.is_empty() || int.len() > 12 || frac.len() > 4 || !digits(int) || !digits(frac) {
        return Err(bad());
    }
    if s.ends_with('.') {
        return Err(bad());
    }
    let int: i64 = int.parse().map_err(|_| bad())?;
    let frac: i64 = format!("{frac:0<4}").parse().map_err(|_| bad())?;
    Ok(int * 10_000 + frac)
}

/// How one session shows prices, times and volumes.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub anon: Option<Anon>,
    pub base: Timeframe,
    pub price_scale: u8,
}

/// The open time of the base bar that closes at `t`.
fn open_of_close(base: Timeframe, t: i64) -> i64 {
    base.bucket_start(t - 1)
}

impl View {
    /// Sets `field` of `obj` to a price: an index string, or ticks with `<field>Decimal`.
    pub fn put_price(&self, obj: &mut Map<String, Value>, field: &str, ticks: Option<i64>) {
        match (self.anon, ticks) {
            (_, None) => {
                obj.insert(field.into(), Value::Null);
            }
            (Some(a), Some(t)) => {
                obj.insert(field.into(), self.index(&a, t).into());
            }
            (None, Some(t)) => {
                obj.insert(field.into(), t.into());
                obj.insert(
                    format!("{field}Decimal"),
                    format_scaled(t, self.price_scale).into(),
                );
            }
        }
    }

    fn index(&self, a: &Anon, ticks: i64) -> String {
        format_scaled(a.index(ticks), INDEX_SCALE as u8)
    }

    /// A price in the agent's terms, for messages.
    pub fn say(&self, ticks: i64) -> String {
        match self.anon {
            Some(a) => self.index(&a, ticks),
            None => format!("{ticks} ({})", format_scaled(ticks, self.price_scale)),
        }
    }

    /// A bar by its open time: its label, or the time.
    pub fn bar(&self, open_time: i64) -> Value {
        match self.anon {
            Some(a) => a.label(open_time).into(),
            None => open_time.into(),
        }
    }

    /// A cut or another close time: the label of the bar closing then, or the time.
    pub fn close_time(&self, t: i64) -> Value {
        match self.anon {
            Some(_) => self.bar(open_of_close(self.base, t)),
            None => t.into(),
        }
    }

    /// The ticks of a price the agent gave: an index rounded as `round`, or ticks at the
    /// pair's scale (`scale` was checked). An index outside [`MIN_LEVEL`] ..= [`MAX_LEVEL`]
    /// is refused before it is converted, and a conversion that still fails gets the same
    /// refusal, so no answer depends on the reference price.
    pub fn ticks(&self, what: &str, p: &PriceInput, round: Round) -> Result<i64, String> {
        match (self.anon, p) {
            (Some(a), PriceInput::Index(s)) => {
                let units = parse_index(what, s)?;
                if !(MIN_LEVEL..=MAX_LEVEL).contains(&units) {
                    return Err(LEVEL_RANGE.into());
                }
                a.ticks(units, round).map_err(|_| LEVEL_RANGE.to_owned())
            }
            (Some(_), PriceInput::Ticks(_)) => Err(format!(
                "{what} must be an index value as a string, like \"98.5000\", in an anonymized session"
            )),
            (None, PriceInput::Ticks(t)) => Ok(*t),
            (None, PriceInput::Index(_)) => Err(format!(
                "{what} must be integer ticks at the pair's priceScale {}",
                self.price_scale
            )),
        }
    }

    /// The open time of the bar the agent named: by number when anonymized (as the labels
    /// count them), else its open time as given. Whether it is a revealed bar is the
    /// engine's check.
    ///
    /// A bar number beyond [`MAX_BAR_NUMBER`] and a time outside ±(2^53 - 1) are refused here
    /// with [`BAR_REFUSED`]: a bound that does not depend on the session's start, so where the
    /// refusal changes cannot date the session.
    pub fn bar_open(&self, bar: i64) -> Result<i64, String> {
        let refused = || BAR_REFUSED.to_owned();
        match self.anon {
            None if bar.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() => Err(refused()),
            None => Ok(bar),
            Some(_) if bar.unsigned_abs() > MAX_BAR_NUMBER => Err(refused()),
            Some(a) => a.bar_open(bar).ok_or_else(refused),
        }
    }

    /// A bar by its open time in the agent's input terms: its number when anonymized (the
    /// integer of its label), else the time.
    pub fn bar_number(&self, open_time: i64) -> Value {
        match self.anon {
            None => open_time.into(),
            Some(a) => a.bar_number(open_time).into(),
        }
    }

    /// A drawing of the session at `cut`: its kind, label and points in the agent's terms,
    /// the level at the cut of a level or a trend (`null` where a trend has none), and the
    /// bar it was drawn on.
    pub fn drawing(&self, d: &ViewDrawing, cut: i64) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), d.id.as_str().into());
        let point = |a: sandchart_core::Anchor| {
            let mut p = Map::new();
            p.insert("bar".into(), self.bar_number(a.t));
            self.put_price(&mut p, "price", Some(a.p));
            Value::Object(p)
        };
        let level = d.shape.level().map(|l| l.at(cut));
        let (kind, points) = match d.shape {
            Shape::Level { .. } => ("level", None),
            Shape::Trend { a, b, extend_right } => ("trend", Some((a, b, extend_right))),
            Shape::Zone { a, b, extend_right } => ("zone", Some((a, b, extend_right))),
        };
        m.insert("kind".into(), kind.into());
        m.insert("label".into(), json!(d.label));
        if let Some(level) = level {
            self.put_price(&mut m, "level", level);
        }
        if let Some((a, b, extend)) = points {
            m.insert("from".into(), point(a));
            m.insert("to".into(), point(b));
            m.insert("extend".into(), extend.into());
        }
        m.insert(
            "since".into(),
            self.bar_number(open_of_close(self.base, d.since)),
        );
        Value::Object(m)
    }

    /// A trade; its side is `buy` or `sell`, as the agent sends it.
    pub fn trade(&self, t: &Trade) -> Value {
        if self.anon.is_none() {
            let mut v = wire::trade(t, self.price_scale);
            v["side"] = side_name(t.side).into();
            return v;
        }
        let mut m = Map::new();
        m.insert("side".into(), side_name(t.side).into());
        m.insert("entry".into(), self.close_time(t.entry_fill_time));
        self.put_price(&mut m, "entryPrice", Some(t.entry_price));
        self.put_price(&mut m, "initialStop", Some(t.initial_stop));
        self.put_price(&mut m, "stop", Some(t.stop));
        self.put_price(&mut m, "take", t.take);
        m.insert(
            "exit".into(),
            t.exit_time.map_or(Value::Null, |e| self.bar(e)),
        );
        self.put_price(&mut m, "exitPrice", t.exit_price);
        m.insert("reason".into(), json!(t.reason));
        m.insert("ambiguous".into(), t.ambiguous.into());
        m.insert("r".into(), json!(t.r));
        Value::Object(m)
    }

    /// The session's state: the cut, the last close, the open trade, the closed-trade
    /// count, the statistics in R, and whether it caught up with real time.
    pub fn state(&self, st: &ReplayState, close: i64) -> Value {
        let open = st
            .trades
            .last()
            .filter(|t| matches!(t.reason, ExitReason::Open | ExitReason::Unfinished));
        let closed =
            st.trades.iter().filter(|t| t.reason.is_closed()).count() + st.trades_from as usize;
        let mut m = Map::new();
        m.insert("cut".into(), self.close_time(st.cut));
        self.put_price(&mut m, "close", Some(close));
        m.insert(
            "openTrade".into(),
            open.map_or(Value::Null, |t| self.trade(t)),
        );
        m.insert("closedTrades".into(), closed.into());
        m.insert("stats".into(), wire::stats(&st.stats));
        m.insert("caughtUp".into(), st.caught_up.into());
        m.insert(
            "marks".into(),
            json!({
                "drawings": st.marks.drawings.len(),
                "notes": st.marks.notes.len(),
                "indicators": st.marks.indicators.len(),
            }),
        );
        Value::Object(m)
    }

    pub fn newer_error(&self, e: &str) -> String {
        match self.anon {
            Some(_) => NEWER_FAILED.into(),
            None => e.into(),
        }
    }

    /// A line drawing's level at the cut with its kind, or a channel's `upper` and `lower`
    /// edges; `None` off the line, and for a drawing with any anchor at or after the cut
    /// (on a bar not revealed yet), a channel's third point included: it was drawn knowing
    /// later bars.
    pub fn level(&self, id: &str, body: &DrawingBody, cut: i64) -> Option<Value> {
        let (kind, latest) = match body {
            DrawingBody::Hline { .. } => ("hline", i64::MIN),
            DrawingBody::Hray { a } => ("hray", a.t),
            DrawingBody::Trend { a, b, .. } => ("trend", a.t.max(b.t)),
            DrawingBody::Channel { a, b, c, .. } => ("channel", a.t.max(b.t).max(c.t)),
            _ => return None,
        };
        if latest >= cut {
            return None;
        }
        let mut m = Map::new();
        m.insert("id".into(), id.into());
        m.insert("kind".into(), kind.into());
        match Watch::of_drawing(body)? {
            Watch::One(level) => self.put_price(&mut m, "level", Some(level.at(cut)?)),
            Watch::Edges { lower, upper } => {
                let (lo, hi) = (lower.at(cut), upper.at(cut));
                if lo.is_none() && hi.is_none() {
                    return None;
                }
                self.put_price(&mut m, "upper", hi);
                self.put_price(&mut m, "lower", lo);
            }
        }
        Some(Value::Object(m))
    }

    /// One indicator's output over the bars of `times` (in an anonymized session it ran on
    /// index prices): its marker series by bar, for the answer's `indicators`, and its
    /// value series, one value per bar of `times` (`null` where the module has none), for
    /// the bars' `ind`.
    pub fn indicator(
        &self,
        meta: &Meta,
        times: &[i64],
        computed: Computed,
    ) -> (Value, Vec<(String, Vec<Value>)>) {
        let (mut markers, mut values) = (Vec::new(), Vec::new());
        for s in computed.series {
            match s.data {
                // A band (a fill between two lines) has no values of its own.
                SeriesData::Values(v) if v.is_empty() => {}
                SeriesData::Values(v) => {
                    let at = |i: usize| v.get(i).copied().filter(|x| x.is_finite());
                    values.push((s.id, (0..times.len()).map(|i| json!(at(i))).collect()));
                }
                SeriesData::Markers(marks) => markers.push(json!({
                    "id": s.id,
                    "markers": marks.into_iter().map(|m| json!({
                        "bar": times.get(m.index as usize).map_or(Value::Null, |&t| self.bar(t)),
                        "shape": m.shape,
                        "text": self.marker_text(m.text),
                    })).collect::<Vec<_>>(),
                })),
            }
        }
        (json!({ "module": meta.id, "series": markers }), values)
    }

    /// A marker's text; in an anonymized session one with a digit is left out, as it could
    /// carry a real price or time.
    fn marker_text(&self, text: Option<String>) -> Option<String> {
        text.filter(|t| self.anon.is_none() || !t.bytes().any(|b| b.is_ascii_digit()))
    }

    /// What made a step stop at a candidate bar: the markers on it, or the touched drawing
    /// and its level there, all from the engine's check.
    pub fn candidate(&self, c: &Candidate) -> Value {
        let mut m = Map::new();
        match c {
            Candidate::Markers { open_time, marks } => {
                m.insert("bar".into(), self.bar(*open_time));
                let marks: Vec<Value> = marks
                    .iter()
                    .map(|k| json!({ "shape": k.shape, "text": self.marker_text(k.text.clone()) }))
                    .collect();
                m.insert("markers".into(), marks.into());
            }
            Candidate::Touch {
                open_time,
                drawing,
                level,
            } => {
                m.insert("bar".into(), self.bar(*open_time));
                m.insert("drawing".into(), drawing.as_str().into());
                self.put_price(&mut m, "level", Some(*level));
            }
        }
        Value::Object(m)
    }
}

/// An indicator the session switched on: its id, module and parameters by id.
pub fn active_indicator(i: &ViewIndicator) -> Value {
    let params: Map<String, Value> = i
        .params
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    json!({ "id": i.id, "module": i.module, "params": params })
}

pub fn side_name(s: Side) -> &'static str {
    match s {
        Side::Long => "buy",
        Side::Short => "sell",
    }
}

pub fn stopped_name(s: Stopped) -> &'static str {
    match s {
        Stopped::Candidate => "candidate",
        Stopped::TradeClosed => "tradeClosed",
        Stopped::MaxBars => "maxBars",
        Stopped::CaughtUp => "caughtUp",
        Stopped::AtEnd => "atEnd",
    }
}

/// How a stop or a take in index terms rounds to a tick: a stop away from the entry (down
/// for a long, up for a short), a take to the nearest tick.
pub fn rounding(side: Side, stop: bool) -> Round {
    match (side, stop) {
        (Side::Long, true) => Round::Down,
        (Side::Short, true) => Round::Up,
        (_, false) => Round::Nearest,
    }
}

/// A buy needs stop < entry < take, a sell take < entry < stop; the refusal states the
/// values as applied.
pub fn check_levels(
    view: &View,
    side: Side,
    entry: i64,
    stop: i64,
    take: i64,
) -> Result<(), String> {
    let fine = match side {
        Side::Long => stop < entry && entry < take,
        Side::Short => take < entry && entry < stop,
    };
    if fine {
        return Ok(());
    }
    let rule = match side {
        Side::Long => "a buy needs its stop below the entry and its take above it",
        Side::Short => "a sell needs its stop above the entry and its take below it",
    };
    Err(format!(
        "{rule}: entry {} (the last close), stop {}, take {} as applied",
        view.say(entry),
        view.say(stop),
        view.say(take)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_values_parse_exactly() {
        assert_eq!(parse_index("stop", "98.5"), Ok(985_000));
        assert_eq!(parse_index("stop", "98.5000"), Ok(985_000));
        assert_eq!(parse_index("stop", "100"), Ok(1_000_000));
        assert_eq!(parse_index("stop", "0.0001"), Ok(1));
        for bad in ["", "98.", ".5", "98.50001", "-1", "1e3", "9 8", "98,5"] {
            assert!(parse_index("stop", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_failed_step_says_whether_the_session_moved() {
        let e = EngineError::Indicator("bad period at 61443.01".into());
        let moved = "; the session moved, and replay_status shows where it is";
        assert_eq!(step_failed(&e, false, false), "bad period at 61443.01");
        assert_eq!(
            step_failed(&e, false, true),
            format!("bad period at 61443.01{moved}")
        );
        assert_eq!(step_failed(&e, true, true), format!("{HIDDEN}{moved}"));
    }

    #[test]
    fn indicator_bars_must_be_the_answers_bars() {
        let values = |n: usize| Computed {
            first_time: 1,
            last_time: 2,
            series: vec![sandchart_indicators::SeriesOut {
                id: "sma".into(),
                data: SeriesData::Values(vec![1.0; n]),
            }],
            log: String::new(),
        };
        let refused = Err("builtin.sma did not run over the revealed bars".to_owned());
        assert_eq!(aligned("builtin.sma", &[1, 2], &[1, 2], &values(2)), Ok(()));
        assert_eq!(
            aligned("builtin.sma", &[2, 3], &[1, 2], &values(2)),
            refused
        );
        // A value series of another length would put values on the wrong bars; a band's is
        // empty.
        assert_eq!(aligned("builtin.sma", &[1, 2], &[1, 2], &values(0)), Ok(()));
        assert_eq!(
            aligned("builtin.sma", &[1, 2], &[1, 2], &values(1)),
            refused
        );
        assert_eq!(
            aligned("builtin.sma", &[1, 2], &[1, 2], &values(3)),
            refused
        );
    }

    #[test]
    fn only_safe_engine_messages_reach_an_anonymized_agent() {
        let e = EngineError::Replay("command 2: no open trade to close".into());
        assert_eq!(engine_message(&e, true), NO_TRADE);
        assert_eq!(engine_message(&e, false), NO_TRADE);
        let e = EngineError::Replay(
            "the newest 1h candles could not be loaded: BTCUSDT at 1700000000000".into(),
        );
        assert_eq!(engine_message(&e, true), HIDDEN);
        assert!(engine_message(&e, false).contains("BTCUSDT"));
        let e = EngineError::Replay("drawing abc does not exist".into());
        assert_eq!(engine_message(&e, true), "drawing abc does not exist");
        let e = EngineError::Indicator("price 61443.01".into());
        assert_eq!(engine_message(&e, true), HIDDEN);
    }
}
