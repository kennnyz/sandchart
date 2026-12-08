//! Session marks: what an agent (or later a person) leaves on a replay session besides
//! trades, each made at a cut so a viewer can show it in step with the bars.
//!
//! A mark is an event: [`Mark`] carries the cut it was made at (`time`) and what it did
//! (draw, erase, note, switch an indicator on or off). [`view`] replays the marks up to a
//! cut into what is on the chart there. [`check`] holds the rules the engine applies before
//! it appends a mark; [`check_all`] checks a file's whole list.
//!
//! JSON of a mark is one object, `kind` in snake_case and the other fields in camelCase,
//! unknown fields refused:
//!
//! ```json
//! {"kind":"draw","time":10800000,"id":"d1","shape":{"shape":"level","p":95},"label":"support"}
//! {"kind":"draw","time":18000000,"id":"d2","shape":{"shape":"zone","a":{"t":7200000,"p":110},"b":{"t":14400000,"p":121},"extendRight":true}}
//! {"kind":"erase","time":21600000,"id":"d1"}
//! {"kind":"note","time":14400000,"text":"took the long at the support"}
//! {"kind":"indicator_on","time":10800000,"id":"i1","module":"builtin.ema","params":[["period",20],["k",2.0]]}
//! {"kind":"indicator_off","time":21600000,"id":"i1"}
//! ```
//!
//! A shape is an object tagged by `shape` (`level`, `trend` or `zone`). Parameters are
//! `[name, value]` pairs in order; a value is a plain JSON number, boolean or string, an
//! integer written without a decimal point and a float always with one (`2.0`), so they read
//! back as the kind they were.

use serde::{Deserialize, Serialize};

use crate::alert::Level;
use crate::decimal::JS_SAFE_MAX;
use crate::drawing::{Anchor, check_anchor, check_int, rescale_ticks};
use crate::model::Candle;
use crate::replay::closing_at;
use crate::timeframe::Timeframe;

pub const MAX_MARKS: usize = 2_000;
pub const MAX_ACTIVE_DRAWINGS: usize = 30;
pub const MAX_ACTIVE_INDICATORS: usize = 5;
pub const MAX_MARK_NOTE_BYTES: usize = 500;
pub const MAX_MARK_LABEL_BYTES: usize = 40;
pub const MAX_MODULE_BYTES: usize = 64;
pub const MAX_PARAMS: usize = 16;
pub const MAX_PARAM_NAME_BYTES: usize = 32;

/// An anchor as a mark writes it: `{"t", "p"}`, nothing else.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Anchor", deny_unknown_fields)]
struct AnchorDef {
    t: i64,
    p: i64,
}

/// What a draw mark puts on the chart. Prices are ticks; an anchor's `t` is the open time
/// of a base candle that closed at or before the mark's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "shape",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Shape {
    /// A horizontal level.
    Level { p: i64 },
    /// A line through two points at different times.
    Trend {
        #[serde(with = "AnchorDef")]
        a: Anchor,
        #[serde(with = "AnchorDef")]
        b: Anchor,
        extend_right: bool,
    },
    /// A rectangle between two points with different prices.
    Zone {
        #[serde(with = "AnchorDef")]
        a: Anchor,
        #[serde(with = "AnchorDef")]
        b: Anchor,
        extend_right: bool,
    },
}

impl Shape {
    /// The level a level or a trend line puts at each time, as alerts and touches read it;
    /// `None` for a zone. A trend line is not extended to the left.
    pub fn level(&self) -> Option<Level> {
        match *self {
            Shape::Level { p } => Some(Level::Flat { p }),
            Shape::Trend { a, b, extend_right } => Some(Level::Line {
                a,
                b,
                extend_left: false,
                extend_right,
                log: false,
            }),
            Shape::Zone { .. } => None,
        }
    }

    /// The shape with every price expressed at `to` decimal places; `None` on overflow.
    pub(crate) fn rescaled(&self, from: u8, to: u8) -> Option<Shape> {
        let px = |v: i64| rescale_ticks(v, from, to);
        let anchor = |a: Anchor| {
            Some(Anchor {
                t: a.t,
                p: px(a.p)?,
            })
        };
        Some(match *self {
            Shape::Level { p } => Shape::Level { p: px(p)? },
            Shape::Trend { a, b, extend_right } => Shape::Trend {
                a: anchor(a)?,
                b: anchor(b)?,
                extend_right,
            },
            Shape::Zone {
                a: oa,
                b: ob,
                extend_right,
            } => {
                let (mut a, mut b) = (anchor(oa)?, anchor(ob)?);
                if a.p == b.p && oa.p != ob.p {
                    (a.p, b.p) = one_tick_apart(a.p, ob.p > oa.p);
                }
                Shape::Zone { a, b, extend_right }
            }
        })
    }
}

/// The edges of a zone that rounding put on one tick `p`, one tick apart again: the later
/// edge (b) above or below the earlier one as it was (`up`), both at least one tick and
/// inside ±(2^53 - 1); where b cannot move, a moves the other way.
pub fn one_tick_apart(p: i64, up: bool) -> (i64, i64) {
    let max = JS_SAFE_MAX;
    let t = p.clamp(1, max);
    match up {
        true if t < max => (t, t + 1),
        true => (t - 1, t),
        false if t > 1 => (t, t - 1),
        false => (t + 1, t),
    }
}

/// An indicator parameter, the core mirror of the indicator host's: the engine converts one
/// to the other. JSON is the plain value (see the module docs).
#[derive(Debug, Clone, PartialEq)]
pub enum ParamValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Choice(String),
}

impl Serialize for ParamValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            ParamValue::Int(v) => s.serialize_i64(*v),
            ParamValue::Float(v) => s.serialize_f64(*v),
            ParamValue::Bool(v) => s.serialize_bool(*v),
            ParamValue::Choice(v) => s.serialize_str(v),
        }
    }
}

struct ParamVisitor;

impl serde::de::Visitor<'_> for ParamVisitor {
    type Value = ParamValue;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a number, true or false, or a string")
    }

    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<ParamValue, E> {
        Ok(ParamValue::Int(v))
    }

    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<ParamValue, E> {
        i64::try_from(v).map(ParamValue::Int).map_err(|_| {
            E::custom(format!(
                "the integer parameter {v} is outside the 64-bit range"
            ))
        })
    }

    fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<ParamValue, E> {
        Ok(ParamValue::Float(v))
    }

    fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<ParamValue, E> {
        Ok(ParamValue::Bool(v))
    }

    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<ParamValue, E> {
        Ok(ParamValue::Choice(v.to_owned()))
    }
}

impl<'de> Deserialize<'de> for ParamValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(ParamVisitor)
    }
}

/// What a mark did.
#[derive(Debug, Clone, PartialEq)]
pub enum MarkBody {
    /// Puts a shape on the chart; `id` is [`next_id`] for a drawing.
    Draw {
        id: String,
        shape: Shape,
        label: Option<String>,
    },
    /// Removes an active drawing.
    Erase {
        id: String,
    },
    Note {
        text: String,
    },
    /// Switches a module on with these parameters; `id` is [`next_id`] for an indicator.
    IndicatorOn {
        id: String,
        module: String,
        params: Vec<(String, ParamValue)>,
    },
    /// Switches an active indicator off.
    IndicatorOff {
        id: String,
    },
}

/// A mark made at the cut `time`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "MarkWire", into = "MarkWire")]
pub struct Mark {
    pub time: i64,
    pub body: MarkBody,
}

/// The JSON layout of a [`Mark`]: one object with `kind` and `time` side by side.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum MarkWire {
    Draw {
        time: i64,
        id: String,
        shape: Shape,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Erase {
        time: i64,
        id: String,
    },
    Note {
        time: i64,
        text: String,
    },
    IndicatorOn {
        time: i64,
        id: String,
        module: String,
        params: Vec<(String, ParamValue)>,
    },
    IndicatorOff {
        time: i64,
        id: String,
    },
}

impl From<MarkWire> for Mark {
    fn from(w: MarkWire) -> Mark {
        let (time, body) = match w {
            MarkWire::Draw {
                time,
                id,
                shape,
                label,
            } => (time, MarkBody::Draw { id, shape, label }),
            MarkWire::Erase { time, id } => (time, MarkBody::Erase { id }),
            MarkWire::Note { time, text } => (time, MarkBody::Note { text }),
            MarkWire::IndicatorOn {
                time,
                id,
                module,
                params,
            } => (time, MarkBody::IndicatorOn { id, module, params }),
            MarkWire::IndicatorOff { time, id } => (time, MarkBody::IndicatorOff { id }),
        };
        Mark { time, body }
    }
}

impl From<Mark> for MarkWire {
    fn from(m: Mark) -> MarkWire {
        let time = m.time;
        match m.body {
            MarkBody::Draw { id, shape, label } => MarkWire::Draw {
                time,
                id,
                shape,
                label,
            },
            MarkBody::Erase { id } => MarkWire::Erase { time, id },
            MarkBody::Note { text } => MarkWire::Note { time, text },
            MarkBody::IndicatorOn { id, module, params } => MarkWire::IndicatorOn {
                time,
                id,
                module,
                params,
            },
            MarkBody::IndicatorOff { id } => MarkWire::IndicatorOff { time, id },
        }
    }
}

/// An active drawing; `since` is the time of the mark that drew it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewDrawing {
    pub id: String,
    pub shape: Shape,
    pub label: Option<String>,
    pub since: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewNote {
    pub time: i64,
    pub text: String,
}

/// An active indicator; `since` is the time of the mark that switched it on.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewIndicator {
    pub id: String,
    pub module: String,
    pub params: Vec<(String, ParamValue)>,
    pub since: i64,
}

/// What is on the chart at a cut.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarksView {
    pub drawings: Vec<ViewDrawing>,
    pub notes: Vec<ViewNote>,
    pub indicators: Vec<ViewIndicator>,
}

/// What the marks with `time <= cut` leave on the chart, in the order they were made.
pub fn view(marks: &[Mark], cut: i64) -> MarksView {
    let mut v = MarksView::default();
    for m in marks.iter().take_while(|m| m.time <= cut) {
        match &m.body {
            MarkBody::Draw { id, shape, label } => v.drawings.push(ViewDrawing {
                id: id.clone(),
                shape: *shape,
                label: label.clone(),
                since: m.time,
            }),
            MarkBody::Erase { id } => v.drawings.retain(|d| d.id != *id),
            MarkBody::Note { text } => v.notes.push(ViewNote {
                time: m.time,
                text: text.clone(),
            }),
            MarkBody::IndicatorOn { id, module, params } => v.indicators.push(ViewIndicator {
                id: id.clone(),
                module: module.clone(),
                params: params.clone(),
                since: m.time,
            }),
            MarkBody::IndicatorOff { id } => v.indicators.retain(|i| i.id != *id),
        }
    }
    v
}

/// The id the next `Draw` / `IndicatorOn` gets: "d<n>" / "i<n>", n = how many of that kind
/// were ever made + 1.
pub fn next_id(marks: &[Mark], indicator: bool) -> String {
    let made = marks
        .iter()
        .filter(|m| match m.body {
            MarkBody::Draw { .. } => !indicator,
            MarkBody::IndicatorOn { .. } => indicator,
            _ => false,
        })
        .count();
    format!("{}{}", if indicator { 'i' } else { 'd' }, made + 1)
}

/// Ids of the drawings (or the indicators) still active after `marks`.
fn active(marks: &[Mark], indicator: bool) -> Vec<&str> {
    let mut ids: Vec<&str> = Vec::new();
    for m in marks {
        match (&m.body, indicator) {
            (MarkBody::Draw { id, .. }, false) | (MarkBody::IndicatorOn { id, .. }, true) => {
                ids.push(id)
            }
            (MarkBody::Erase { id }, false) | (MarkBody::IndicatorOff { id }, true) => {
                ids.retain(|a| a != id)
            }
            _ => {}
        }
    }
    ids
}

/// An anchor inside ±(2^53 - 1) on the open time of a candle that closed by `time`.
fn check_point(
    what: &str,
    a: Anchor,
    time: i64,
    base: Timeframe,
    candles: &[Candle],
) -> Result<(), String> {
    check_anchor(what, a)?;
    let i = candles.partition_point(|c| c.open_time < a.t);
    if candles.get(i).is_none_or(|c| c.open_time != a.t) {
        return Err(format!("{what}: {} is not the open time of a candle", a.t));
    }
    let closes = base.close_time(a.t);
    if closes > time {
        return Err(format!(
            "{what}: the candle at {} closes at {closes}, after the mark's time {time}",
            a.t
        ));
    }
    Ok(())
}

fn check_shape(
    shape: &Shape,
    time: i64,
    base: Timeframe,
    candles: &[Candle],
) -> Result<(), String> {
    match *shape {
        Shape::Level { p } => check_int("price", p),
        Shape::Trend { a, b, .. } | Shape::Zone { a, b, .. } => {
            check_point("point a", a, time, base, candles)?;
            check_point("point b", b, time, base, candles)?;
            match shape {
                Shape::Trend { .. } if a.t == b.t => {
                    Err("a trend line needs two points at different times".into())
                }
                Shape::Zone { .. } if a.p == b.p => Err("a zone needs two different prices".into()),
                _ => Ok(()),
            }
        }
    }
}

fn check_params(params: &[(String, ParamValue)]) -> Result<(), String> {
    if params.len() > MAX_PARAMS {
        return Err(format!(
            "an indicator takes at most {MAX_PARAMS} parameters, not {}",
            params.len()
        ));
    }
    for (i, (name, v)) in params.iter().enumerate() {
        if params[..i].iter().any(|(n, _)| n == name) {
            return Err(format!("parameter {name:?} is given twice; give it once"));
        }
        if name.is_empty() || name.len() > MAX_PARAM_NAME_BYTES {
            return Err(format!(
                "a parameter name needs 1 to {MAX_PARAM_NAME_BYTES} bytes, not {}",
                name.len()
            ));
        }
        if let ParamValue::Float(f) = v
            && !f.is_finite()
        {
            return Err(format!("parameter {name:?} is {f}, not a finite number"));
        }
        // A JavaScript number holds it exactly, as the UI needs.
        if let ParamValue::Int(n) = v {
            check_int(&format!("parameter {name:?}"), *n)?;
        }
    }
    Ok(())
}

/// Checks `next` as the mark after `marks` (ids, limits, anchors against `candles` of `base`): the engine calls it before appending.
pub fn check(
    marks: &[Mark],
    next: &Mark,
    base: Timeframe,
    candles: &[Candle],
) -> Result<(), String> {
    if marks.len() >= MAX_MARKS {
        return Err(format!("a session holds at most {MAX_MARKS} marks"));
    }
    if let Some(last) = marks.last()
        && next.time < last.time
    {
        return Err(format!(
            "the mark's time {} comes before time {} of the previous mark",
            next.time, last.time
        ));
    }
    match &next.body {
        MarkBody::Draw { id, shape, label } => {
            let want = next_id(marks, false);
            if *id != want {
                return Err(format!("a new drawing gets the id {want}, not {id}"));
            }
            if active(marks, false).len() >= MAX_ACTIVE_DRAWINGS {
                return Err(format!(
                    "at most {MAX_ACTIVE_DRAWINGS} drawings at a time; erase one first"
                ));
            }
            if let Some(l) = label
                && (l.is_empty() || l.len() > MAX_MARK_LABEL_BYTES)
            {
                return Err(format!(
                    "a label needs 1 to {MAX_MARK_LABEL_BYTES} bytes, not {}",
                    l.len()
                ));
            }
            check_shape(shape, next.time, base, candles)
        }
        MarkBody::Erase { id } => {
            if !active(marks, false).contains(&id.as_str()) {
                return Err(format!("no drawing {id} to erase"));
            }
            Ok(())
        }
        MarkBody::Note { text } => {
            if text.is_empty() || text.len() > MAX_MARK_NOTE_BYTES {
                return Err(format!(
                    "a note needs 1 to {MAX_MARK_NOTE_BYTES} bytes of text, not {}",
                    text.len()
                ));
            }
            Ok(())
        }
        MarkBody::IndicatorOn { id, module, params } => {
            let want = next_id(marks, true);
            if *id != want {
                return Err(format!("a new indicator gets the id {want}, not {id}"));
            }
            if active(marks, true).len() >= MAX_ACTIVE_INDICATORS {
                return Err(format!(
                    "at most {MAX_ACTIVE_INDICATORS} indicators at a time; switch one off first"
                ));
            }
            if module.is_empty() || module.len() > MAX_MODULE_BYTES {
                return Err(format!(
                    "an indicator module id needs 1 to {MAX_MODULE_BYTES} bytes, not {}",
                    module.len()
                ));
            }
            check_params(params)
        }
        MarkBody::IndicatorOff { id } => {
            if !active(marks, true).contains(&id.as_str()) {
                return Err(format!("no indicator {id} to switch off"));
            }
            Ok(())
        }
    }
}

/// Checks a whole list (a file's): times ascending and within start..=cut, then `check` for each.
/// A mark's time must also be the close time of a candle, since a mark is made at a cut.
/// The first mark that breaks a rule is reported, numbered from 1.
pub fn check_all(
    marks: &[Mark],
    base: Timeframe,
    candles: &[Candle],
    start: i64,
    cut: i64,
) -> Result<(), String> {
    for (i, m) in marks.iter().enumerate() {
        let n = i + 1;
        let t = m.time;
        if t < start || t > cut {
            return Err(format!(
                "mark {n}: time {t} is outside the replay ({start}..={cut})"
            ));
        }
        if closing_at(base, candles, t).is_none() {
            return Err(format!(
                "mark {n}: time {t} is not the close time of a candle"
            ));
        }
        check(&marks[..i], m, base, candles).map_err(|e| format!("mark {n}: {e}"))?;
    }
    Ok(())
}
