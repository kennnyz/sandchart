//! Built-in relative strength index (Wilder), with two levels.

use sandchart_indicator::{
    Candle, Indicator, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params, SeriesData,
    SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct Rsi;

fn level(id: &str, label: &str, default: f64) -> ParamSpec {
    ParamSpec {
        id: id.into(),
        label: label.into(),
        kind: ParamKind::Float((0.0, 100.0)),
        default: ParamValue::Float(default),
    }
}

fn line(id: &str, label: &str, color: u8) -> SeriesSpec {
    SeriesSpec {
        id: id.into(),
        label: label.into(),
        kind: SeriesKind::Line,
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

impl Indicator for Rsi {
    fn meta() -> Meta {
        Meta {
            id: "builtin.rsi".into(),
            name: "RSI".into(),
            version: "0.2.0".into(),
            description: "Relative strength index, Wilder smoothing".into(),
            params: vec![
                ParamSpec {
                    id: "period".into(),
                    label: "Period".into(),
                    kind: ParamKind::Int((2, 1000)),
                    default: ParamValue::Int(14),
                },
                ParamSpec {
                    id: "source".into(),
                    label: "Source".into(),
                    kind: ParamKind::Choice(ta::SOURCES.iter().map(|s| s.to_string()).collect()),
                    default: ParamValue::Choice("close".into()),
                },
                level("upper", "Upper level", 70.0),
                level("lower", "Lower level", 30.0),
            ],
            series: vec![
                line("rsi", "RSI", 4),
                line("upper", "Upper", 7),
                line("lower", "Lower", 7),
                SeriesSpec {
                    id: "levels".into(),
                    label: "Levels".into(),
                    kind: SeriesKind::Band(("upper".into(), "lower".into())),
                    pane: Pane::Own,
                    color: 7,
                },
            ],
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let period = usize::try_from(p.int("period")?).map_err(|_| "period must be positive")?;
        let (upper, lower) = (p.float("upper")?, p.float("lower")?);
        if lower >= upper {
            return Err("the lower level must be below the upper level".into());
        }
        let src = ta::source(&candles, p.choice("source")?)?;
        // Change at bar i is src[i] - src[i-1]; bar 0 has none.
        let mut gain = vec![f64::NAN; src.len()];
        let mut loss = vec![f64::NAN; src.len()];
        for i in 1..src.len() {
            let d = src[i] - src[i - 1];
            gain[i] = d.max(0.0);
            loss[i] = (-d).max(0.0);
        }
        let (g, l) = (ta::rma(&gain, period), ta::rma(&loss, period));
        let rsi: Vec<f64> = g
            .iter()
            .zip(&l)
            .map(|(g, l)| {
                if l == &0.0 {
                    if g == &0.0 { 50.0 } else { 100.0 }
                } else {
                    100.0 - 100.0 / (1.0 + g / l)
                }
            })
            .collect();
        let n = rsi.len();
        Ok(vec![
            values("rsi", rsi),
            values("upper", vec![upper; n]),
            values("lower", vec![lower; n]),
            values("levels", Vec::new()),
        ])
    }
}

sandchart_indicator::export!(Rsi with_types_in sandchart_indicator::bindings);
