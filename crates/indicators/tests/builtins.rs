//! The built-in indicators against reference values, the repaint check, and
//! the performance and fuel budgets.

use std::path::Path;
use std::time::{Duration, Instant};

use sandchart_indicators::{
    Bar, DEFAULT_FUEL, Limits, MarkerShape, Module, ParamValue, REPAINT_BARS, REPAINT_PREFIXES,
    RepaintAt, RunError, Runtime, SeriesData, builtins, check_repaint, sample_bars,
};

fn load_all(rt: &Runtime) -> Vec<(&'static str, Module)> {
    builtins()
        .iter()
        .map(|(id, bytes)| (*id, rt.load(bytes).unwrap()))
        .collect()
}

fn builtin(rt: &Runtime, id: &str) -> Module {
    let bytes = builtins().iter().find(|(i, _)| *i == id).unwrap().1;
    rt.load(bytes).unwrap()
}

fn runtime() -> Runtime {
    Runtime::new(Limits::default(), None).unwrap()
}

/// `reference.csv`: header, then one row per bar; an empty cell is NaN.
struct Reference {
    bars: Vec<Bar>,
    columns: Vec<(String, Vec<f64>)>,
}

impl Reference {
    fn load() -> Reference {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/reference.csv");
        let text = std::fs::read_to_string(&path).unwrap();
        let mut lines = text.lines();
        let header: Vec<&str> = lines.next().unwrap().split(',').collect();
        assert_eq!(
            header[..6],
            ["time", "open", "high", "low", "close", "volume"]
        );
        let mut columns: Vec<(String, Vec<f64>)> = header[6..]
            .iter()
            .map(|n| (n.to_string(), Vec::new()))
            .collect();
        let mut bars = Vec::new();
        for line in lines {
            let cells: Vec<&str> = line.split(',').collect();
            let f = |i: usize| cells[i].parse::<f64>().unwrap();
            bars.push(Bar {
                time: cells[0].parse().unwrap(),
                open: f(1),
                high: f(2),
                low: f(3),
                close: f(4),
                volume: f(5),
            });
            for (k, (_, col)) in columns.iter_mut().enumerate() {
                let c = cells[6 + k];
                col.push(if c.is_empty() {
                    f64::NAN
                } else {
                    c.parse().unwrap()
                });
            }
        }
        Reference { bars, columns }
    }

    fn column(&self, name: &str) -> &[f64] {
        &self.columns.iter().find(|(n, _)| n == name).unwrap().1
    }
}

fn values<'a>(out: &'a sandchart_indicators::Output, id: &str) -> &'a [f64] {
    match &out.series.iter().find(|s| s.id == id).unwrap().data {
        SeriesData::Values(v) => v,
        SeriesData::Markers(_) => panic!("{id} is markers"),
    }
}

fn assert_matches(label: &str, got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "{label}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        if w.is_nan() {
            assert!(g.is_nan(), "{label}[{i}]: got {g}, want NaN");
        } else {
            let tol = 1e-9 * w.abs().max(1.0);
            assert!((g - w).abs() <= tol, "{label}[{i}]: got {g}, want {w}");
        }
    }
}

fn check(id: &str, params: &[(String, ParamValue)], pairs: &[(&str, &str)]) {
    let rt = runtime();
    let reference = Reference::load();
    let out = builtin(&rt, id).compute(params, &reference.bars).unwrap();
    for (series, column) in pairs {
        assert_matches(
            &format!("{id}/{series}"),
            values(&out, series),
            reference.column(column),
        );
    }
}

#[test]
fn sma_matches_reference() {
    check("builtin.sma", &[], &[("sma", "sma20")]);
}

#[test]
fn ema_matches_reference() {
    check("builtin.ema", &[], &[("ema", "ema20")]);
}

#[test]
fn bollinger_matches_reference() {
    check(
        "builtin.bollinger",
        &[],
        &[
            ("basis", "bb_basis"),
            ("upper", "bb_upper"),
            ("lower", "bb_lower"),
        ],
    );
}

#[test]
fn rsi_matches_reference() {
    check("builtin.rsi", &[], &[("rsi", "rsi14")]);
}

#[test]
fn macd_matches_reference() {
    check(
        "builtin.macd",
        &[],
        &[
            ("macd", "macd"),
            ("signal", "macd_signal"),
            ("hist", "macd_hist"),
        ],
    );
}

#[test]
fn rsi_levels_are_constant() {
    let rt = runtime();
    let out = builtin(&rt, "builtin.rsi")
        .compute(&[], &sample_bars(50))
        .unwrap();
    assert!(values(&out, "upper").iter().all(|v| *v == 70.0));
    assert!(values(&out, "lower").iter().all(|v| *v == 30.0));
}

fn param(id: &str, v: ParamValue) -> (String, ParamValue) {
    (id.to_string(), v)
}

fn choice(id: &str, v: &str) -> (String, ParamValue) {
    param(id, ParamValue::Choice(v.into()))
}

#[test]
fn atr_matches_reference() {
    check("builtin.atr", &[], &[("atr", "atr14")]);
    check(
        "builtin.atr",
        &[choice("smoothing", "sma")],
        &[("atr", "atr14_sma")],
    );
    check(
        "builtin.atr",
        &[choice("smoothing", "ema")],
        &[("atr", "atr14_ema")],
    );
    check(
        "builtin.atr",
        &[param("percent", ParamValue::Boolean(true))],
        &[("atr", "atr14_pct")],
    );
}

#[test]
fn stoch_matches_reference() {
    check("builtin.stoch", &[], &[("k", "stoch_k"), ("d", "stoch_d")]);
}

#[test]
fn stoch_flat_range_is_fifty() {
    let rt = runtime();
    let flat: Vec<Bar> = sample_bars(30)
        .into_iter()
        .map(|b| Bar {
            open: 100.0,
            high: 100.0,
            low: 100.0,
            close: 100.0,
            ..b
        })
        .collect();
    let out = builtin(&rt, "builtin.stoch").compute(&[], &flat).unwrap();
    // %K is defined from bar 14 + 3 - 2, %D two bars later.
    assert!(values(&out, "k")[15..].iter().all(|v| *v == 50.0));
    assert!(values(&out, "d")[17..].iter().all(|v| *v == 50.0));
    assert!(values(&out, "upper").iter().all(|v| *v == 80.0));
    assert!(values(&out, "lower").iter().all(|v| *v == 20.0));
}

#[test]
fn levels_must_be_ordered() {
    let rt = runtime();
    for id in ["builtin.stoch", "builtin.rsi"] {
        let params = [
            param("upper", ParamValue::Float(40.0)),
            param("lower", ParamValue::Float(40.0)),
        ];
        match builtin(&rt, id).compute(&params, &sample_bars(50)) {
            Err(RunError::Indicator(msg)) => {
                assert_eq!(msg, "the lower level must be below the upper level")
            }
            other => panic!("{id}: expected an indicator error, got {other:?}"),
        }
    }
}

#[test]
fn stoch_fuel_budget_at_the_longest_period() {
    let rt = runtime();
    let out = builtin(&rt, "builtin.stoch")
        .compute(&[param("k", ParamValue::Int(500))], &sample_bars(100_000))
        .unwrap();
    println!("stoch k=500 fuel on 100k bars: {}", out.fuel_used);
    assert!(
        out.fuel_used < DEFAULT_FUEL / 4,
        "Stochastic used {} of {DEFAULT_FUEL} fuel",
        out.fuel_used
    );
}

/// The reference bars with times `step` ms apart from the first bar's time.
fn respaced(bars: &[Bar], step: i64) -> Vec<Bar> {
    let t0 = bars[0].time;
    bars.iter()
        .enumerate()
        .map(|(i, b)| Bar {
            time: t0 + i as i64 * step,
            ..*b
        })
        .collect()
}

fn check_vwap(bars: &[Bar], params: &[(String, ParamValue)], pairs: &[(&str, &str)]) {
    let rt = runtime();
    let reference = Reference::load();
    let out = builtin(&rt, "builtin.vwap").compute(params, bars).unwrap();
    for (series, column) in pairs {
        assert_matches(
            &format!("vwap {params:?}/{series}"),
            values(&out, series),
            reference.column(column),
        );
    }
}

#[test]
fn vwap_matches_reference() {
    const DAY: i64 = 86_400_000;
    let r = Reference::load();
    // Hourly bars: `auto` is the UTC day; band 3 is off by default.
    check_vwap(
        &r.bars,
        &[],
        &[
            ("vwap", "vwap"),
            ("upper1", "vwap_u1"),
            ("lower1", "vwap_l1"),
            ("upper2", "vwap_u2"),
            ("lower2", "vwap_l2"),
        ],
    );
    let rt = runtime();
    let out = builtin(&rt, "builtin.vwap").compute(&[], &r.bars).unwrap();
    assert!(values(&out, "upper3").iter().all(|v| v.is_nan()));
    check_vwap(&r.bars, &[choice("anchor", "day")], &[("vwap", "vwap")]);
    check_vwap(
        &r.bars,
        &[choice("anchor", "week")],
        &[("vwap", "vwap_week")],
    );
    // Daily bars: `auto` is the month.
    let days = respaced(&r.bars, DAY);
    check_vwap(
        &days,
        &[],
        &[
            ("vwap", "vwap_d"),
            ("upper1", "vwap_d_u1"),
            ("lower1", "vwap_d_l1"),
        ],
    );
    check_vwap(&days, &[choice("anchor", "month")], &[("vwap", "vwap_d")]);
    check_vwap(
        &days,
        &[choice("anchor", "year")],
        &[("vwap", "vwap_d_year")],
    );
    // Weekly bars: `auto` is the year.
    check_vwap(&respaced(&r.bars, 7 * DAY), &[], &[("vwap", "vwap_w")]);
}

#[test]
fn vwap_starts_at_the_first_period_inside_the_data() {
    let r = Reference::load();
    let rt = runtime();
    let out = builtin(&rt, "builtin.vwap").compute(&[], &r.bars).unwrap();
    let v = values(&out, "vwap");
    // The bars start at 22:13 UTC; the bar at 00:13 begins the first full day.
    assert!(v[0].is_nan() && v[1].is_nan());
    assert!(v[2].is_finite());
    // A new period's first bar sits on its own price, with no deviation.
    let hlc3 = (r.bars[2].high + r.bars[2].low + r.bars[2].close) / 3.0;
    assert_eq!(v[2], hlc3);
    assert_eq!(values(&out, "upper1")[2], hlc3);
}

#[test]
fn volume_ma_matches_reference() {
    check("builtin.volume_ma", &[], &[("ma", "vol_sma20")]);
    check(
        "builtin.volume_ma",
        &[choice("average", "ema")],
        &[("ma", "vol_ema20")],
    );
}

/// Marker indexes of a series, with the text of each, and the shape check.
fn markers(out: &sandchart_indicators::Output, id: &str) -> Vec<(usize, String)> {
    match &out.series.iter().find(|s| s.id == id).unwrap().data {
        SeriesData::Markers(m) => m
            .iter()
            .map(|m| {
                assert_eq!(m.shape, MarkerShape::Up, "{id}: shape");
                (m.index as usize, m.text.clone().unwrap())
            })
            .collect(),
        SeriesData::Values(_) => panic!("{id} is values"),
    }
}

/// The marker list the reference columns `pb`, `sw` and `both` describe.
fn expected_setups(r: &Reference, suffix: &str) -> Vec<(usize, String)> {
    let col = |n: &str| r.column(&format!("setups_{n}{suffix}"));
    let (pb, sw, both) = (col("pb"), col("sw"), col("both"));
    (0..r.bars.len())
        .filter(|&i| pb[i] == 1.0 || sw[i] == 1.0)
        .map(|i| {
            let text = if both[i] == 1.0 {
                "PB+SW"
            } else if pb[i] == 1.0 {
                "PB"
            } else {
                "SW"
            };
            (i, text.to_string())
        })
        .collect()
}

fn setups_params(
    ema: i64,
    lookback: i64,
    pullback: bool,
    sweep: bool,
) -> Vec<(String, ParamValue)> {
    vec![
        ("ema".to_string(), ParamValue::Int(ema)),
        ("lookback".to_string(), ParamValue::Int(lookback)),
        ("pullback".to_string(), ParamValue::Boolean(pullback)),
        ("sweep".to_string(), ParamValue::Boolean(sweep)),
    ]
}

#[test]
fn setups_matches_reference() {
    let rt = runtime();
    let r = Reference::load();
    let m = builtin(&rt, "builtin.setups");
    // Defaults: ema 50, lookback 20, both rules on.
    let out = m.compute(&[], &r.bars).unwrap();
    let want = expected_setups(&r, "");
    assert!(!want.is_empty());
    assert_eq!(markers(&out, "setups"), want);
    // A second parameter set, where the pullback and the double bar occur.
    let out = m
        .compute(&setups_params(20, 5, true, true), &r.bars)
        .unwrap();
    let want = expected_setups(&r, "_20_5");
    assert!(want.iter().any(|(_, t)| t == "PB"));
    assert!(want.iter().any(|(_, t)| t == "PB+SW"));
    assert!(want.iter().any(|(_, t)| t == "SW"));
    assert_eq!(markers(&out, "setups"), want);
}

#[test]
fn setups_flags_switch_a_rule_off() {
    let rt = runtime();
    let r = Reference::load();
    let m = builtin(&rt, "builtin.setups");
    let col = |n: &str| r.column(&format!("setups_{n}_20_5")).to_vec();
    let at = |c: Vec<f64>| -> Vec<usize> { (0..c.len()).filter(|&i| c[i] == 1.0).collect() };
    let run = |pullback, sweep| {
        let out = m
            .compute(&setups_params(20, 5, pullback, sweep), &r.bars)
            .unwrap();
        markers(&out, "setups")
    };
    let only_pb = run(true, false);
    assert_eq!(
        only_pb.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
        at(col("pb"))
    );
    assert!(only_pb.iter().all(|(_, t)| t == "PB"));
    let only_sw = run(false, true);
    assert_eq!(
        only_sw.iter().map(|(i, _)| *i).collect::<Vec<_>>(),
        at(col("sw"))
    );
    assert!(only_sw.iter().all(|(_, t)| t == "SW"));
    assert!(run(false, false).is_empty());
}

#[test]
fn setups_does_not_repaint() {
    let rt = runtime();
    let m = builtin(&rt, "builtin.setups");
    let bars = sample_bars(REPAINT_BARS);
    for params in [
        setups_params(50, 20, true, true),
        setups_params(20, 5, true, true),
    ] {
        let found = check_repaint(&m, &params, &bars, &REPAINT_PREFIXES).unwrap();
        assert_eq!(found, None);
    }
}

#[test]
fn builtin_ids_and_versions() {
    let rt = runtime();
    for (id, module) in load_all(&rt) {
        assert_eq!(module.meta().id, id);
        assert_eq!(module.meta().version, "0.2.0");
    }
}

#[test]
fn macd_fast_ge_slow_is_error() {
    let rt = runtime();
    let m = builtin(&rt, "builtin.macd");
    let params = vec![
        ("fast".to_string(), ParamValue::Int(26)),
        ("slow".to_string(), ParamValue::Int(26)),
    ];
    match m.compute(&params, &sample_bars(100)) {
        Err(RunError::Indicator(msg)) => assert_eq!(msg, "fast must be less than slow"),
        other => panic!("expected an indicator error, got {other:?}"),
    }
}

#[test]
fn builtins_do_not_repaint() {
    let rt = runtime();
    let bars = sample_bars(REPAINT_BARS);
    for (id, module) in load_all(&rt) {
        let params = module.resolve_params(&[]);
        let found = check_repaint(&module, &params, &bars, &REPAINT_PREFIXES).unwrap();
        assert_eq!(found, None, "{id} repaints");
    }
}

#[test]
fn repaint_is_detected() {
    let rt = runtime();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../indicators/target/wasm32-wasip2/release/testguest_repaints.wasm");
    let module = rt.load(&std::fs::read(path).unwrap()).unwrap();
    let found = check_repaint(&module, &[], &sample_bars(REPAINT_BARS), &REPAINT_PREFIXES).unwrap();
    assert_eq!(
        found,
        Some(RepaintAt {
            series: "max".into(),
            index: 0
        })
    );
}

#[test]
fn macd_fuel_budget() {
    let rt = runtime();
    let out = builtin(&rt, "builtin.macd")
        .compute(&[], &sample_bars(100_000))
        .unwrap();
    println!("macd fuel on 100k bars: {}", out.fuel_used);
    assert!(
        out.fuel_used < DEFAULT_FUEL / 20,
        "MACD used {} of {DEFAULT_FUEL} fuel",
        out.fuel_used
    );
}

fn slack() -> f64 {
    std::env::var("SANDCHART_PERF_SLACK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0)
}

/// Best of five runs of all the built-ins with default params; only
/// `compute` is timed.
fn best_total(bars: &[Bar]) -> Duration {
    let rt = runtime();
    let modules = load_all(&rt);
    let params: Vec<_> = modules.iter().map(|(_, m)| m.resolve_params(&[])).collect();
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let mut total = Duration::ZERO;
        for ((id, m), p) in modules.iter().zip(&params) {
            let t = Instant::now();
            m.compute(p, bars).unwrap();
            let d = t.elapsed();
            println!("  {id}: {d:?}");
            total += d;
        }
        println!("total: {total:?}");
        best = best.min(total);
    }
    best
}

#[test]
#[ignore = "timing; run in release: cargo test --release -p sandchart-indicators --test builtins -- --ignored perf_"]
fn perf_builtins_100k() {
    let best = best_total(&sample_bars(100_000));
    // The six built-ins of 0.8 took about 50 ms here; the four of 0.8.1 add about 35.
    let budget = Duration::from_millis(100).mul_f64(slack());
    println!("100k bars, best of 5: {best:?} (budget {budget:?})");
    assert!(best < budget, "{best:?} >= {budget:?}");
}

#[test]
#[ignore = "timing; run in release: cargo test --release -p sandchart-indicators --test builtins -- --ignored perf_"]
fn perf_builtins_5k() {
    let best = best_total(&sample_bars(5_000));
    let budget = Duration::from_millis(5).mul_f64(slack());
    println!("5k bars, best of 5: {best:?} (budget {budget:?})");
    assert!(best < budget, "{best:?} >= {budget:?}");
}
