//! Alerts: a price or a line drawing, a direction, and the rule that decides when one fires
//! (ADR 0007). Prices are ticks at the alert's `price_scale`, as for drawings.

use serde::{Deserialize, Serialize};

use crate::decimal::JS_SAFE_MAX;
use crate::drawing::{Anchor, DrawingBody, MAX_ID_BYTES, rescale_ticks, validate_id};
use crate::model::{Candle, InstrumentId};

/// What an alert watches. JSON is `{ "kind": "price", "price": 100 }` or
/// `{ "kind": "drawing", "drawingId": "d1" }`, the same in the store and over IPC.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AlertKind {
    /// A fixed price in ticks.
    Price { price: i64 },
    /// A line drawing of the same instrument (see [`Watch::of_drawing`]).
    Drawing { drawing_id: String },
}

#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// The price moves from below the level to it or above it.
    Above,
    /// The price moves from above the level to it or below it.
    Below,
    /// Either.
    Cross,
}

impl Direction {
    pub fn code(self) -> &'static str {
        match self {
            Direction::Above => "above",
            Direction::Below => "below",
            Direction::Cross => "cross",
        }
    }

    pub fn from_code(code: &str) -> Option<Direction> {
        match code {
            "above" => Some(Direction::Above),
            "below" => Some(Direction::Below),
            "cross" => Some(Direction::Cross),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    /// Made by the UI: 1 to 64 bytes of `[A-Za-z0-9_-]`.
    pub id: String,
    pub instrument: InstrumentId,
    /// The scale of `kind`'s price and of `triggered_price`.
    pub price_scale: u8,
    pub kind: AlertKind,
    pub direction: Direction,
    /// False once it fired; re-arming sets it again.
    pub active: bool,
    /// Ms since the Unix epoch, set by the engine.
    pub created_at: i64,
    pub triggered_at: Option<i64>,
    pub triggered_price: Option<i64>,
}

/// The level an alert compares the price with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Level {
    /// A price alert or an `hline`.
    Flat { p: i64 },
    /// A trend line: `extend_left` continues it before the earlier anchor, `extend_right`
    /// after the later one; `log` interpolates in log price (see [`Level::at`]).
    Line {
        a: Anchor,
        b: Anchor,
        extend_left: bool,
        extend_right: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        log: bool,
    },
}

/// What a drawing alert watches: one level, or the two edges of a channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Watch {
    One(Level),
    /// `above` watches the upper edge, `below` the lower one, `cross` both.
    Edges {
        lower: Level,
        upper: Level,
    },
}

/// One live update as alerts see it: when it arrived (`t`, ms), the bar it belongs to and
/// that bar's high, low and close so far, in ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Update {
    pub t: i64,
    pub open_time: i64,
    pub high: i64,
    pub low: i64,
    pub close: i64,
}

fn check_int(what: &str, v: i64) -> Result<(), String> {
    if v.unsigned_abs() > JS_SAFE_MAX.unsigned_abs() {
        return Err(format!("{what} {v} is outside ±(2^53 - 1)"));
    }
    Ok(())
}

/// Checks everything that can come from the UI or the store.
pub fn validate(a: &Alert) -> Result<(), String> {
    let ok_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    if a.id.is_empty() || a.id.len() > MAX_ID_BYTES || !a.id.bytes().all(ok_byte) {
        return Err(format!(
            "an alert id must be 1 to {MAX_ID_BYTES} characters from A-Z, a-z, 0-9, _ and -"
        ));
    }
    match &a.kind {
        AlertKind::Price { price } => check_int("alert price", *price)?,
        AlertKind::Drawing { drawing_id } => validate_id(drawing_id)?,
    }
    check_int("created_at", a.created_at)?;
    if let Some(t) = a.triggered_at {
        check_int("triggered_at", t)?;
    }
    if let Some(p) = a.triggered_price {
        check_int("triggered price", p)?;
    }
    Ok(())
}

/// `n / d` rounded half away from zero; `d > 0`.
fn div_round(n: i128, d: i128) -> i128 {
    let (q, r) = (n / d, n % d);
    if r.abs() * 2 >= d { q + n.signum() } else { q }
}

/// ln(2^53), written out: a power past it leaves the safe integer range for any anchor.
const LN_SAFE_MAX: f64 = 36.736_800_569_677_1;

/// `v` rounded half away from zero to a tick; `None` when it is not finite, below one tick
/// or above `JS_SAFE_MAX`.
fn to_tick(v: f64) -> Option<i64> {
    if !(v.is_finite() && (1.0..=JS_SAFE_MAX as f64).contains(&v)) {
        return None;
    }
    let r = v.floor();
    Some(if v - r >= 0.5 { r + 1.0 } else { r } as i64)
}

/// `p0 * (p1 / p0)^(num / den)` before rounding; `None` when an anchor price is zero or less
/// or the exponent is past ln(2^53). `libm` computes the same bits on every target.
fn log_value(p0: i64, p1: i64, num: i128, den: i128) -> Option<f64> {
    if p0 <= 0 || p1 <= 0 {
        return None;
    }
    let e = (num as f64 / den as f64) * libm::log(p1 as f64 / p0 as f64);
    if e.is_nan() || e.abs() > LN_SAFE_MAX {
        return None;
    }
    Some(p0 as f64 * libm::exp(e))
}

/// The level of a log line, in ticks: [`log_value`] rounded by [`to_tick`]. At an anchor it
/// is that anchor's price exactly.
fn log_level(p0: i64, p1: i64, num: i128, den: i128) -> Option<i64> {
    let v = log_value(p0, p1, num, den)?;
    match num {
        0 => Some(p0),
        n if n == den => Some(p1),
        _ => to_tick(v),
    }
}

impl Level {
    /// The level of an `hline` or `trend` drawing; `None` for every other kind.
    pub fn of_drawing(body: &DrawingBody) -> Option<Level> {
        match *body {
            DrawingBody::Hline { p } => Some(Level::Flat { p }),
            DrawingBody::Trend {
                a,
                b,
                extend_left,
                extend_right,
                log,
            } => Some(Level::Line {
                a,
                b,
                extend_left,
                extend_right,
                log,
            }),
            _ => None,
        }
    }

    /// The level at time `t`, in ticks; `None` off the line (outside a segment that is not
    /// extended that way, on a vertical line, or past ±(2^53 - 1)).
    ///
    /// A linear line interpolates in ticks. A log line's level is
    /// `p0 * (p1 / p0)^((t - t0) / (t1 - t0))` rounded half away from zero; it has none when
    /// an anchor price is zero or less, the exponent is past ln(2^53), or the result is below
    /// one tick.
    pub fn at(&self, t: i64) -> Option<i64> {
        let (a, b, extend_left, extend_right, log) = match *self {
            Level::Flat { p } => return Some(p),
            Level::Line {
                a,
                b,
                extend_left,
                extend_right,
                log,
            } => (a, b, extend_left, extend_right, log),
        };
        let (first, last) = if a.t <= b.t { (a, b) } else { (b, a) };
        if first.t == last.t || (t < first.t && !extend_left) || (t > last.t && !extend_right) {
            return None;
        }
        let dt = i128::from(last.t) - i128::from(first.t);
        if log {
            return log_level(first.p, last.p, i128::from(t) - i128::from(first.t), dt);
        }
        let n = (i128::from(last.p) - i128::from(first.p)) * (i128::from(t) - i128::from(first.t));
        let p = i128::from(first.p) + div_round(n, dt);
        i64::try_from(p)
            .ok()
            .filter(|p| p.unsigned_abs() <= JS_SAFE_MAX.unsigned_abs())
    }
}

impl Watch {
    /// The watch of an `hline`, `hray`, `trend` or `channel`; `None` for every other kind,
    /// and for a channel whose offset does not fit (validation refuses those).
    pub fn of_drawing(body: &DrawingBody) -> Option<Watch> {
        match *body {
            // A level that starts at the anchor: before it the alert is silent, as on a ray.
            DrawingBody::Hray { a } => Some(Watch::One(Level::Line {
                a,
                b: Anchor {
                    t: a.t.checked_add(1)?,
                    p: a.p,
                },
                extend_left: false,
                extend_right: true,
                log: false,
            })),
            DrawingBody::Channel {
                a,
                b,
                c,
                extend_left,
                extend_right,
                log,
                ..
            } => {
                let (pa, pb) = channel_parallel(a, b, c, log)?;
                let line = |a, b| Level::Line {
                    a,
                    b,
                    extend_left,
                    extend_right,
                    log,
                };
                let (base, par) = (line(a, b), line(pa, pb));
                Some(if pa.p + pb.p > a.p + b.p {
                    Watch::Edges {
                        lower: base,
                        upper: par,
                    }
                } else {
                    Watch::Edges {
                        lower: par,
                        upper: base,
                    }
                })
            }
            _ => Level::of_drawing(body).map(Watch::One),
        }
    }

    /// [`fires`] on the edge `direction` picks (both for `cross`, the upper edge first);
    /// returns the price it fired at, as [`fires`] does.
    pub fn fires(
        &self,
        direction: Direction,
        prev: &Update,
        cur: &Update,
        same_stream: bool,
    ) -> Option<i64> {
        match self {
            Watch::One(level) => fires(direction, level, prev, cur, same_stream),
            Watch::Edges { lower, upper } => {
                let up = || fires(Direction::Above, upper, prev, cur, same_stream);
                let down = || fires(Direction::Below, lower, prev, cur, same_stream);
                match direction {
                    Direction::Above => up(),
                    Direction::Below => down(),
                    Direction::Cross => fires(Direction::Cross, upper, prev, cur, same_stream)
                        .or_else(|| fires(Direction::Cross, lower, prev, cur, same_stream)),
                }
            }
        }
    }

    /// The level [`touches`] reaches on `bar`, on any edge (the upper one first), for a
    /// replay step's touch condition; `None` when it does not touch.
    pub fn touch(&self, bar: &Candle, prev_close: Option<i64>) -> Option<i64> {
        let hit = |l: &Level| {
            touches(l, bar, prev_close)
                .then(|| l.at(bar.open_time))
                .flatten()
        };
        match self {
            Watch::One(level) => hit(level),
            Watch::Edges { lower, upper } => hit(upper).or_else(|| hit(lower)),
        }
    }
}

/// How far the parallel of a channel lies from its base line, in ticks: `c`'s price less the
/// base line through `a` and `b` at `c`'s time, extended both ways (rounded as [`Level::at`]).
/// `None` when the base line has one time or the offset is past ±(2^53 - 1).
pub fn channel_offset(a: Anchor, b: Anchor, c: Anchor) -> Option<i64> {
    let base = Level::Line {
        a,
        b,
        extend_left: true,
        extend_right: true,
        log: false,
    }
    .at(c.t)?;
    let d = i64::try_from(i128::from(c.p) - i128::from(base)).ok()?;
    (d.unsigned_abs() <= JS_SAFE_MAX.unsigned_abs()).then_some(d)
}

/// The anchors of a channel's parallel, at the times of `a` and `b`. A linear channel shifts
/// them by [`channel_offset`]; a log one multiplies them by the ratio of `c`'s price to the
/// base line's (before rounding) at `c`'s time, each rounded as [`Level::at`], so the
/// channel keeps its width as a price ratio. `None` when the base line has one time, a
/// price is zero or less on a log channel, or a shifted anchor falls outside ±(2^53 - 1)
/// (on a log channel, outside one tick to 2^53 - 1).
pub fn channel_parallel(a: Anchor, b: Anchor, c: Anchor, log: bool) -> Option<(Anchor, Anchor)> {
    if !log {
        let d = channel_offset(a, b, c)?;
        let shift = |x: Anchor| {
            let p = x.p.checked_add(d)?;
            (p.unsigned_abs() <= JS_SAFE_MAX.unsigned_abs()).then_some(Anchor { t: x.t, p })
        };
        return Some((shift(a)?, shift(b)?));
    }
    if a.t == b.t || c.p <= 0 {
        return None;
    }
    let dt = i128::from(b.t) - i128::from(a.t);
    let base = log_value(a.p, b.p, i128::from(c.t) - i128::from(a.t), dt)?;
    let r = c.p as f64 / base;
    let scale = |x: Anchor| {
        Some(Anchor {
            t: x.t,
            p: to_tick(x.p as f64 * r)?,
        })
    };
    Some((scale(a)?, scale(b)?))
}

/// Whether the price of `bar` reaches `level` in a replay (a step's touch condition): the
/// level at the bar's open time lies inside the bar's range, or strictly between
/// `prev_close`, the close before, and the bar's open (it gapped over the level). As for
/// [`fires`], the close before must be on one side of the level: a bar after one that
/// closed exactly on it touches only when its own range reaches it. No level then, no
/// touch.
pub fn touches(level: &Level, bar: &Candle, prev_close: Option<i64>) -> bool {
    let Some(l) = level.at(bar.open_time) else {
        return false;
    };
    (bar.low..=bar.high).contains(&l)
        || prev_close.is_some_and(|c| c.min(bar.open) < l && l < c.max(bar.open))
}

/// The price at which `bar` touches the zone (a rectangle) between anchors `a` and `b` in a
/// replay, `None` when it does not: the bar opens inside the zone's time span (from the
/// earlier anchor's time to the later one's, or on without end when it extends right) and
/// its low-to-high range meets the zone's price range. A gap over the zone does not count.
/// The price is the zone's price nearest the bar's open: the open itself inside the zone,
/// else the edge the bar came to.
pub fn zone_touch(a: Anchor, b: Anchor, extend_right: bool, bar: &Candle) -> Option<i64> {
    let (from, to) = (a.t.min(b.t), a.t.max(b.t));
    let (lo, hi) = (a.p.min(b.p), a.p.max(b.p));
    let within = bar.open_time >= from && (extend_right || bar.open_time <= to);
    (within && bar.low <= hi && bar.high >= lo).then(|| bar.open.clamp(lo, hi))
}

/// Whether an alert of `direction` on `level` fires between the consecutive updates `prev`
/// and `cur`; returns the price it fired at: the close when the close is past the level,
/// else the level (only a wick reached it).
///
/// `above` fires when `prev`'s close was below the level and the price since reached it:
/// in the same bar the close or a new high; in a new bar its high (so a bar that opens past
/// the level, a gap, fires too). `below` mirrors it. An update of an older bar is ignored.
/// When `same_stream` is false (another timeframe fed `prev`), only the closes count, since
/// a longer bar's high may be from before `prev`.
pub fn fires(
    direction: Direction,
    level: &Level,
    prev: &Update,
    cur: &Update,
    same_stream: bool,
) -> Option<i64> {
    let (lo, hi) = if !same_stream {
        (cur.close, cur.close)
    } else if cur.open_time == prev.open_time {
        (
            if cur.low < prev.low {
                cur.low
            } else {
                cur.close
            },
            if cur.high > prev.high {
                cur.high
            } else {
                cur.close
            },
        )
    } else if cur.open_time > prev.open_time {
        (cur.low, cur.high)
    } else {
        return None;
    };
    let was = level.at(prev.t)?;
    let now = level.at(cur.t)?;
    let up = prev.close < was && hi >= now;
    let down = prev.close > was && lo <= now;
    match direction {
        Direction::Above | Direction::Cross if up => Some(cur.close.max(now)),
        Direction::Below | Direction::Cross if down => Some(cur.close.min(now)),
        _ => None,
    }
}

impl Alert {
    /// The alert with its prices at `to` decimal places; `None` on overflow.
    pub fn rescaled(&self, to: u8) -> Option<Alert> {
        let from = self.price_scale;
        let kind = match &self.kind {
            AlertKind::Price { price } => AlertKind::Price {
                price: rescale_ticks(*price, from, to)?,
            },
            AlertKind::Drawing { .. } => self.kind.clone(),
        };
        let triggered_price = match self.triggered_price {
            Some(p) => Some(rescale_ticks(p, from, to)?),
            None => None,
        };
        Some(Alert {
            price_scale: to,
            kind,
            triggered_price,
            ..self.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_and_direction_json() {
        assert_eq!(
            serde_json::to_value(AlertKind::Drawing {
                drawing_id: "d1".into()
            })
            .unwrap(),
            serde_json::json!({ "kind": "drawing", "drawingId": "d1" })
        );
        assert_eq!(
            serde_json::to_value(AlertKind::Price { price: 5 }).unwrap(),
            serde_json::json!({ "kind": "price", "price": 5 })
        );
        for d in [Direction::Above, Direction::Below, Direction::Cross] {
            assert_eq!(serde_json::to_value(d).unwrap(), d.code());
            assert_eq!(Direction::from_code(d.code()), Some(d));
        }
        assert_eq!(Direction::from_code("up"), None);
    }

    #[test]
    fn of_drawing_takes_hlines_and_trend_lines_only() {
        assert_eq!(
            Level::of_drawing(&DrawingBody::Hline { p: 7 }),
            Some(Level::Flat { p: 7 })
        );
        let note = DrawingBody::Note {
            t: 0,
            text: "x".into(),
        };
        assert_eq!(Level::of_drawing(&note), None);
    }

    #[test]
    fn rescaled_moves_the_price_and_the_triggered_price() {
        let a = Alert {
            id: "a".into(),
            instrument: InstrumentId {
                source: "binance".into(),
                symbol: "X".into(),
            },
            price_scale: 2,
            kind: AlertKind::Price { price: 12_345 },
            direction: Direction::Cross,
            active: false,
            created_at: 1,
            triggered_at: Some(2),
            triggered_price: Some(12_350),
        };
        let r = a.rescaled(1).unwrap();
        assert_eq!(r.kind, AlertKind::Price { price: 1_235 });
        assert_eq!(r.triggered_price, Some(1_235));
        assert_eq!(r.price_scale, 1);
        assert_eq!(a.rescaled(30), None);
    }

    #[test]
    fn rules_outside_the_shared_fixture() {
        let mut a = Alert {
            id: "a".into(),
            instrument: InstrumentId {
                source: "binance".into(),
                symbol: "X".into(),
            },
            price_scale: 2,
            kind: AlertKind::Price { price: 1 },
            direction: Direction::Above,
            active: true,
            created_at: JS_SAFE_MAX + 1,
            triggered_at: None,
            triggered_price: None,
        };
        assert!(validate(&a).unwrap_err().contains("created_at"));
        a.created_at = 0;
        a.triggered_price = Some(-JS_SAFE_MAX - 1);
        assert!(validate(&a).unwrap_err().contains("triggered price"));
    }
}
