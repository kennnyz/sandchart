//! Built-in long setups: a pullback to an EMA and a sweep of the recent low,
//! as markers under the candles. Long side only.
//!
//! * Pullback (`PB`): the close is above the EMA, the low touched it or went
//!   below, and the previous `lookback` closes were all above the EMA.
//! * Sweep (`SW`): the low is below the lowest low of the previous `lookback`
//!   bars and the close is back above that low.
//!
//! A bar that has both gets one marker, `PB+SW`. The marker on a bar uses
//! only that bar and the bars before it, so it never repaints.

use std::collections::VecDeque;

use sandchart_indicator::{
    Candle, Indicator, Marker, MarkerShape, Meta, Pane, ParamKind, ParamSpec, ParamValue, Params,
    SeriesData, SeriesKind, SeriesOut, SeriesSpec, ta,
};

struct Setups;

impl Indicator for Setups {
    fn meta() -> Meta {
        Meta {
            id: "builtin.setups".into(),
            name: "Long setups".into(),
            version: "0.2.0".into(),
            description: "Marks a pullback to an EMA and a sweep of the recent low".into(),
            params: vec![
                ParamSpec {
                    id: "ema".into(),
                    label: "EMA period".into(),
                    kind: ParamKind::Int((5, 400)),
                    default: ParamValue::Int(50),
                },
                ParamSpec {
                    id: "lookback".into(),
                    label: "Lookback bars".into(),
                    kind: ParamKind::Int((3, 200)),
                    default: ParamValue::Int(20),
                },
                ParamSpec {
                    id: "pullback".into(),
                    label: "Pullback".into(),
                    kind: ParamKind::Boolean,
                    default: ParamValue::Boolean(true),
                },
                ParamSpec {
                    id: "sweep".into(),
                    label: "Sweep".into(),
                    kind: ParamKind::Boolean,
                    default: ParamValue::Boolean(true),
                },
            ],
            series: vec![SeriesSpec {
                id: "setups".into(),
                label: "Setups".into(),
                kind: SeriesKind::Markers,
                pane: Pane::Price,
                color: 4,
            }],
        }
    }

    fn compute(
        params: Vec<(String, ParamValue)>,
        candles: Vec<Candle>,
    ) -> Result<Vec<SeriesOut>, String> {
        let p = Params::new(params);
        let ema = usize::try_from(p.int("ema")?).map_err(|_| "ema must be positive")?;
        let lookback =
            usize::try_from(p.int("lookback")?).map_err(|_| "lookback must be positive")?;
        let (pullback, sweep) = (p.boolean("pullback")?, p.boolean("sweep")?);

        let close: Vec<f64> = candles.iter().map(|c| c.close).collect();
        let e = ta::ema(&close, ema);

        // Bars in a row, ending at the previous bar, that closed above a defined EMA.
        let mut above_run = 0usize;
        // Indexes of the lows of the last `lookback` bars, lowest first (a monotonic queue).
        let mut window: VecDeque<usize> = VecDeque::new();
        let mut marks = Vec::new();
        for (i, c) in candles.iter().enumerate() {
            while window.front().is_some_and(|&j| j + lookback < i) {
                window.pop_front();
            }
            let pb = pullback && above_run >= lookback && c.close > e[i] && c.low <= e[i];
            let sw = sweep
                && i >= lookback
                && window.front().is_some_and(|&j| {
                    let floor = candles[j].low;
                    c.low < floor && c.close > floor
                });
            let text = match (pb, sw) {
                (true, true) => Some("PB+SW"),
                (true, false) => Some("PB"),
                (false, true) => Some("SW"),
                (false, false) => None,
            };
            if let Some(text) = text {
                marks.push(Marker {
                    index: i as u32,
                    shape: MarkerShape::Up,
                    text: Some(text.into()),
                });
            }
            above_run = if c.close > e[i] { above_run + 1 } else { 0 };
            while window.back().is_some_and(|&j| candles[j].low >= c.low) {
                window.pop_back();
            }
            window.push_back(i);
        }
        Ok(vec![SeriesOut {
            id: "setups".into(),
            data: SeriesData::Markers(marks),
        }])
    }
}

sandchart_indicator::export!(Setups with_types_in sandchart_indicator::bindings);
