//! Built-in average true range: a moving average of the true range, Wilder's
//! by default, optionally in percent of the close.

use sandchart_indicator::{
    Candle, Indicator, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params, SeriesData,
    SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct Atr;

impl Indicator for Atr {
    fn meta() -> Meta {
        Meta {
            id: "builtin.atr".into(),
            name: "ATR".into(),
            version: "0.2.0".into(),
            description: "Average true range, Wilder smoothing by default".into(),
            params: vec![
                ParamSpec {
                    id: "period".into(),
                    label: "Period".into(),
                    kind: ParamKind::Int((1, 1000)),
                    default: ParamValue::Int(14),
                },
                ParamSpec {
                    id: "smoothing".into(),
                    label: "Smoothing".into(),
                    kind: ParamKind::Choice(vec!["rma".into(), "sma".into(), "ema".into()]),
                    default: ParamValue::Choice("rma".into()),
                },
                ParamSpec {
                    id: "percent".into(),
                    label: "In percent of price".into(),
                    kind: ParamKind::Boolean,
                    default: ParamValue::Boolean(false),
                },
            ],
            series: vec![SeriesSpec {
                id: "atr".into(),
                label: "ATR".into(),
                kind: SeriesKind::Line,
                pane: Pane::Own,
                color: 6,
            }],
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let period = usize::try_from(p.int("period")?).map_err(|_| "period must be positive")?;
        // The first bar has no previous close: its range is high - low.
        let tr: Vec<f64> = candles
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let range = c.high - c.low;
                match i.checked_sub(1).map(|j| candles[j].close) {
                    Some(prev) => range.max((c.high - prev).abs()).max((c.low - prev).abs()),
                    None => range,
                }
            })
            .collect();
        let mut atr = match p.choice("smoothing")? {
            "rma" => ta::rma(&tr, period),
            "sma" => ta::sma(&tr, period),
            "ema" => ta::ema(&tr, period),
            other => return Err(format!("unknown smoothing \"{other}\"")),
        };
        if p.boolean("percent")? {
            for (a, c) in atr.iter_mut().zip(&candles) {
                *a = 100.0 * *a / c.close;
            }
        }
        Ok(vec![SeriesOut {
            id: "atr".into(),
            data: SeriesData::Values(atr),
        }])
    }
}

sandchart_indicator::export!(Atr with_types_in sandchart_indicator::bindings);
