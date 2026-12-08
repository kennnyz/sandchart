//! Built-in stochastic oscillator (slow by default): where the close sits in
//! the recent high-low range, smoothed, with a signal line and two levels.

use sandchart_indicator::{
    Candle, Indicator, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params, SeriesData,
    SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct Stoch;

fn int(id: &str, label: &str, max: i64, default: i64) -> ParamSpec {
    ParamSpec {
        id: id.into(),
        label: label.into(),
        kind: ParamKind::Int((1, max)),
        default: ParamValue::Int(default),
    }
}

fn level(id: &str, label: &str, default: f64) -> ParamSpec {
    ParamSpec {
        id: id.into(),
        label: label.into(),
        kind: ParamKind::Float((0.0, 100.0)),
        default: ParamValue::Float(default),
    }
}

fn spec(id: &str, label: &str, kind: SeriesKind, color: u8) -> SeriesSpec {
    SeriesSpec {
        id: id.into(),
        label: label.into(),
        kind,
        pane: Pane::Own,
        color,
    }
}

fn values(id: &str, v: Vec<f64>) -> SeriesOut {
    SeriesOut {
        id: id.into(),
        data: SeriesData::Values(v),
    }
}

/// Rolling maximum (`max = true`) or minimum of `period` values, `NaN` until
/// the first full window and for a window that holds a `NaN`, like
/// `ta::highest` and `ta::lowest`, but in linear time (a monotonic queue of
/// indexes), so a long period stays inside the fuel limit.
fn rolling(src: &[f64], period: usize, max: bool) -> Vec<f64> {
    let mut out = vec![f64::NAN; src.len()];
    let mut queue = std::collections::VecDeque::new();
    let mut last_nan = None;
    for (i, &x) in src.iter().enumerate() {
        if x.is_nan() {
            last_nan = Some(i);
        }
        let beats = |q: f64| if max { x >= q } else { x <= q };
        while queue.back().is_some_and(|&j: &usize| beats(src[j])) {
            queue.pop_back();
        }
        queue.push_back(i);
        if period == 0 || i + 1 < period {
            continue;
        }
        let start = i + 1 - period;
        while queue.front().is_some_and(|&j| j < start) {
            queue.pop_front();
        }
        if last_nan.is_none_or(|j| j < start) {
            out[i] = src[queue[0]];
        }
    }
    out
}

fn positive(p: &Params, id: &str) -> Result<usize, String> {
    usize::try_from(p.int(id)?).map_err(|_| format!("{id} must be positive"))
}

impl Indicator for Stoch {
    fn meta() -> Meta {
        Meta {
            id: "builtin.stoch".into(),
            name: "Stochastic".into(),
            version: "0.2.0".into(),
            description: "Stochastic oscillator: %K smoothed, %D its average, and two levels"
                .into(),
            params: vec![
                int("k", "%K period", 500, 14),
                int("smooth", "%K smoothing", 100, 3),
                int("d", "%D period", 100, 3),
                level("upper", "Upper level", 80.0),
                level("lower", "Lower level", 20.0),
            ],
            series: vec![
                spec("k", "%K", SeriesKind::Line, 0),
                spec("d", "%D", SeriesKind::Line, 1),
                spec("upper", "Upper", SeriesKind::Line, 7),
                spec("lower", "Lower", SeriesKind::Line, 7),
                spec(
                    "levels",
                    "Levels",
                    SeriesKind::Band(("upper".into(), "lower".into())),
                    7,
                ),
            ],
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let (k, smooth, d) = (
            positive(&p, "k")?,
            positive(&p, "smooth")?,
            positive(&p, "d")?,
        );
        let (upper, lower) = (p.float("upper")?, p.float("lower")?);
        if lower >= upper {
            return Err("the lower level must be below the upper level".into());
        }
        let high: Vec<f64> = candles.iter().map(|c| c.high).collect();
        let low: Vec<f64> = candles.iter().map(|c| c.low).collect();
        let (hh, ll) = (rolling(&high, k, true), rolling(&low, k, false));
        // A flat range (HH == LL) has no position in it: the middle, 50.
        let raw: Vec<f64> = candles
            .iter()
            .zip(hh.iter().zip(&ll))
            .map(|(c, (h, l))| {
                if h == l {
                    50.0
                } else {
                    100.0 * (c.close - l) / (h - l)
                }
            })
            .collect();
        let pk = ta::sma(&raw, smooth);
        let pd = ta::sma(&pk, d);
        let n = candles.len();
        Ok(vec![
            values("k", pk),
            values("d", pd),
            values("upper", vec![upper; n]),
            values("lower", vec![lower; n]),
            values("levels", Vec::new()),
        ])
    }
}

sandchart_indicator::export!(Stoch with_types_in sandchart_indicator::bindings);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolling_agrees_with_ta() {
        let n = f64::NAN;
        let src = [
            3., 1., 4., 1., 5., 9., 2., 6., n, 5., 3., 5., 8., 9., 7., 9.,
        ];
        for period in 0..=src.len() + 1 {
            for (max, want) in [
                (true, ta::highest(&src, period)),
                (false, ta::lowest(&src, period)),
            ] {
                let got = rolling(&src, period, max);
                let same = got
                    .iter()
                    .zip(&want)
                    .all(|(g, w)| g == w || (g.is_nan() && w.is_nan()));
                assert!(same, "period {period}, max {max}: {got:?} vs {want:?}");
            }
        }
    }
}
