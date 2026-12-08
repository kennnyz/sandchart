//! Built-in anchored VWAP: the volume-weighted average price since the start
//! of the UTC day, week, month or year, with bands at volume-weighted standard
//! deviations around it.

use sandchart_indicator::{
    Candle, Indicator, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params, SeriesData,
    SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct Vwap;

const DAY_MS: i64 = 86_400_000;
const ANCHORS: [&str; 5] = ["auto", "day", "week", "month", "year"];
/// Band series ids, upper then lower, for multipliers 1, 2 and 3.
const BANDS: [(&str, &str); 3] = [
    ("upper1", "lower1"),
    ("upper2", "lower2"),
    ("upper3", "lower3"),
];

fn line(id: &str, label: &str, color: u8) -> SeriesSpec {
    SeriesSpec {
        id: id.into(),
        label: label.into(),
        kind: SeriesKind::Line,
        pane: Pane::Price,
        color,
    }
}

fn mult(id: &str, label: &str, default: f64) -> ParamSpec {
    ParamSpec {
        id: id.into(),
        label: label.into(),
        kind: ParamKind::Float((0.0, 10.0)),
        default: ParamValue::Float(default),
    }
}

/// `(year, month)` of a day counted from 1970-01-01 (proleptic Gregorian;
/// H. Hinnant's `civil_from_days`).
fn year_month(days: i64) -> (i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month)
}

/// A number that is the same for every bar time of one anchor period.
fn period(time: i64, anchor: &str) -> i64 {
    let day = time.div_euclid(DAY_MS);
    match anchor {
        "day" => day,
        // 1970-01-01 was a Thursday; weeks start on Monday.
        "week" => (day + 3).div_euclid(7),
        "month" => {
            let (y, m) = year_month(day);
            y * 12 + m
        }
        _ => year_month(day).0,
    }
}

/// The anchor that `auto` stands for, from the spacing of the first two bars
/// (the same in every prefix of the data, so the choice never repaints).
fn auto_anchor(candles: &[Candle]) -> &'static str {
    let step = match candles {
        [a, b, ..] => b.time - a.time,
        _ => 0,
    };
    if step < DAY_MS {
        "day"
    } else if step < 7 * DAY_MS {
        "month"
    } else {
        "year"
    }
}

impl Indicator for Vwap {
    fn meta() -> Meta {
        let mut series = vec![line("vwap", "VWAP", 3)];
        for (i, (up, lo)) in BANDS.iter().enumerate() {
            series.push(line(up, &format!("Upper {}", i + 1), 7));
            series.push(line(lo, &format!("Lower {}", i + 1), 7));
        }
        series.push(SeriesSpec {
            id: "fill".into(),
            label: "Fill".into(),
            kind: SeriesKind::Band(("upper1".into(), "lower1".into())),
            pane: Pane::Price,
            color: 7,
        });
        Meta {
            id: "builtin.vwap".into(),
            name: "VWAP".into(),
            version: "0.2.0".into(),
            description: "Volume-weighted average price since the start of the UTC day, week, \
                          month or year, with standard deviation bands"
                .into(),
            params: vec![
                ParamSpec {
                    id: "anchor".into(),
                    label: "Anchor".into(),
                    kind: ParamKind::Choice(ANCHORS.iter().map(|s| s.to_string()).collect()),
                    default: ParamValue::Choice("auto".into()),
                },
                ParamSpec {
                    id: "source".into(),
                    label: "Source".into(),
                    kind: ParamKind::Choice(ta::SOURCES.iter().map(|s| s.to_string()).collect()),
                    default: ParamValue::Choice("hlc3".into()),
                },
                mult("band1", "Band 1 deviations (0: off)", 1.0),
                mult("band2", "Band 2 deviations (0: off)", 2.0),
                mult("band3", "Band 3 deviations (0: off)", 0.0),
            ],
            series,
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let anchor = match p.choice("anchor")? {
            "auto" => auto_anchor(&candles),
            a if ANCHORS.contains(&a) => a,
            other => return Err(format!("unknown anchor \"{other}\"")),
        };
        let mults = [p.float("band1")?, p.float("band2")?, p.float("band3")?];
        let src = ta::source(&candles, p.choice("source")?)?;
        let n = candles.len();
        let mut vwap = vec![f64::NAN; n];
        let mut bands = [(); 3].map(|_| (vec![f64::NAN; n], vec![f64::NAN; n]));
        // The first period began before the data, so its sums are partial:
        // nothing is drawn until a period starts inside the data.
        let mut started = false;
        // Sums of v, v·d and v·d² with d = price - base, base = the period's
        // first price: small deviations keep the variance exact enough.
        let (mut base, mut sv, mut svd, mut svd2) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..n {
            let (c, price) = (&candles[i], src[i]);
            if i == 0 || period(c.time, anchor) != period(candles[i - 1].time, anchor) {
                started = i > 0;
                (base, sv, svd, svd2) = (price, 0.0, 0.0, 0.0);
            }
            let d = price - base;
            sv += c.volume;
            svd += c.volume * d;
            svd2 += c.volume * d * d;
            if !started || sv <= 0.0 {
                continue;
            }
            let mean = svd / sv;
            let sd = (svd2 / sv - mean * mean).max(0.0).sqrt();
            vwap[i] = base + mean;
            for ((up, lo), m) in bands.iter_mut().zip(mults) {
                if m > 0.0 {
                    up[i] = vwap[i] + m * sd;
                    lo[i] = vwap[i] - m * sd;
                }
            }
        }
        let out = |id: &str, v| SeriesOut {
            id: id.into(),
            data: SeriesData::Values(v),
        };
        let mut series = vec![out("vwap", vwap)];
        for ((up, lo), (up_id, lo_id)) in bands.into_iter().zip(BANDS) {
            series.push(out(up_id, up));
            series.push(out(lo_id, lo));
        }
        series.push(out("fill", Vec::new()));
        Ok(series)
    }
}

sandchart_indicator::export!(Vwap with_types_in sandchart_indicator::bindings);
