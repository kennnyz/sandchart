//! Built-in moving average of volume. The app draws it over the volume bars,
//! on their scale, rather than in a pane of its own.

use sandchart_indicator::{
    Candle, Indicator, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params, SeriesData,
    SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct VolumeMa;

impl Indicator for VolumeMa {
    fn meta() -> Meta {
        Meta {
            id: "builtin.volume_ma".into(),
            name: "Volume MA".into(),
            version: "0.2.0".into(),
            description: "Moving average of volume, drawn over the volume bars".into(),
            params: vec![
                ParamSpec {
                    id: "period".into(),
                    label: "Period".into(),
                    kind: ParamKind::Int((1, 1000)),
                    default: ParamValue::Int(20),
                },
                ParamSpec {
                    id: "average".into(),
                    label: "Average".into(),
                    kind: ParamKind::Choice(vec!["sma".into(), "ema".into()]),
                    default: ParamValue::Choice("sma".into()),
                },
            ],
            // `own` in the contract; the app moves this module's line onto the volume.
            series: vec![SeriesSpec {
                id: "ma".into(),
                label: "MA".into(),
                kind: SeriesKind::Line,
                pane: Pane::Own,
                color: 1,
            }],
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let period = usize::try_from(p.int("period")?).map_err(|_| "period must be positive")?;
        let volume: Vec<f64> = candles.iter().map(|c| c.volume).collect();
        let ma = match p.choice("average")? {
            "sma" => ta::sma(&volume, period),
            "ema" => ta::ema(&volume, period),
            other => return Err(format!("unknown average \"{other}\"")),
        };
        Ok(vec![SeriesOut {
            id: "ma".into(),
            data: SeriesData::Values(ma),
        }])
    }
}

sandchart_indicator::export!(VolumeMa with_types_in sandchart_indicator::bindings);
