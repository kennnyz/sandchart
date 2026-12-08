//! `simulate` and the replay file against the hand-written cases in `fixtures/replay.json`,
//! which the UI mock's TEST-ONLY copy is checked against too.

use sandchart_core::aggregate::aggregate;
use sandchart_core::marks::{Mark, MarkBody, Shape};
use sandchart_core::orders::{Account, OrderSide, OrderType};
use sandchart_core::replay::{
    Command, MAX_CANDLES, MAX_COMMANDS, MAX_FILE_BYTES, ReplayFile, Simulation, candle_hash,
    legacy_account, revealed, simulate,
};
use sandchart_core::{Anchor, Candle, Instrument, InstrumentId, Side, Timeframe};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    base: String,
    candles: Vec<[i64; 5]>,
    start: i64,
    cut: i64,
    commands: Vec<Command>,
    /// `[priceScale, qtyScale]`, `[0, 0]` when missing.
    #[serde(default)]
    scales: (u8, u8),
    /// The legacy account of the price scale when missing.
    account: Option<Account>,
    expect: Option<serde_json::Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct FileCase {
    name: String,
    file: serde_json::Value,
    expect: Option<serde_json::Value>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Chart {
    cut: i64,
    candles: Vec<[i64; 6]>,
}

#[derive(Deserialize)]
struct View {
    name: String,
    base: String,
    tf: String,
    candles: Vec<[i64; 6]>,
    start: i64,
    cut: i64,
    commands: Vec<Command>,
    charts: Vec<Chart>,
    expect: serde_json::Value,
}

#[derive(Deserialize)]
struct MarksCase {
    name: String,
    /// Fields of the version 3 file to replace; `null` removes the field.
    change: serde_json::Map<String, serde_json::Value>,
    marks: Option<usize>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct V3 {
    file: serde_json::Value,
    text: Vec<String>,
    expect: serde_json::Value,
}

#[derive(Deserialize)]
struct V1WithMarks {
    name: String,
    case: String,
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marks {
    v2_case: String,
    v2_text: Vec<String>,
    v3: V3,
    cases: Vec<MarksCase>,
    v1_with_marks: V1WithMarks,
}

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
    files: Vec<FileCase>,
    views: Vec<View>,
    marks: Marks,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/replay.json")).unwrap()
}

fn candles(rows: &[[i64; 5]]) -> Vec<Candle> {
    rows.iter()
        .map(|&[open_time, open, high, low, close]| Candle {
            open_time,
            open,
            high,
            low,
            close,
            volume: 0,
        })
        .collect()
}

fn rows6(rows: &[[i64; 6]]) -> Vec<Candle> {
    rows.iter()
        .map(|&[open_time, open, high, low, close, volume]| Candle {
            open_time,
            open,
            high,
            low,
            close,
            volume,
        })
        .collect()
}

fn tf(code: &str) -> Timeframe {
    Timeframe::from_code(code).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// `got` has every value `want` lists, numbers with a fraction within 1e-9. The legacy cases
/// list only the fields a trade and the statistics had before orders; an expectation with
/// `free` (the order cases) lists every field, which is checked too.
fn matches(got: &serde_json::Value, want: &serde_json::Value, path: &str, full: bool) {
    use serde_json::Value;
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => {
            if full {
                let keys = |m: &serde_json::Map<String, Value>| {
                    m.keys().cloned().collect::<std::collections::BTreeSet<_>>()
                };
                let (gk, wk) = (keys(g), keys(w));
                assert_eq!(gk, wk, "{path}: fields");
            }
            for (k, wv) in w {
                let gv = g.get(k).unwrap_or_else(|| panic!("{path}.{k}: missing"));
                matches(gv, wv, &format!("{path}.{k}"), full);
            }
        }
        (Value::Array(g), Value::Array(w)) => {
            assert_eq!(g.len(), w.len(), "{path}: length");
            for (i, (gv, wv)) in g.iter().zip(w).enumerate() {
                matches(gv, wv, &format!("{path}[{i}]"), full);
            }
        }
        (Value::Number(g), Value::Number(w)) if g.is_f64() || w.is_f64() => {
            let (g, w) = (g.as_f64().unwrap(), w.as_f64().unwrap());
            assert!(close(g, w), "{path}: {g} != {w}");
        }
        _ => assert_eq!(got, want, "{path}"),
    }
}

fn assert_sim(got: &Simulation, want: &serde_json::Value, name: &str) {
    let full = want.get("free").is_some();
    matches(&serde_json::to_value(got).unwrap(), want, name, full);
}

#[test]
fn simulate_matches_the_fixture() {
    let cases = fixture().cases;
    assert!(cases.len() >= 15);
    for c in &cases {
        let account = c.account.unwrap_or(legacy_account(c.scales.0));
        let got = simulate(
            tf(&c.base),
            &candles(&c.candles),
            c.start,
            c.cut,
            c.scales,
            account,
            &c.commands,
        );
        match (&c.expect, &c.error) {
            (Some(want), None) => assert_sim(&got.unwrap(), want, &c.name),
            (None, Some(msg)) => assert_eq!(got.unwrap_err(), *msg, "{}", c.name),
            _ => panic!("{}: needs exactly one of expect and error", c.name),
        }
    }
}

#[test]
fn files_match_the_fixture() {
    for c in &fixture().files {
        let bytes = serde_json::to_vec(&c.file).unwrap();
        let got = ReplayFile::from_json(&bytes);
        match (&c.expect, &c.error) {
            (Some(want), None) => assert_sim(&got.unwrap().1, want, &c.name),
            // serde adds where in the text it failed; the fixture holds the message before it.
            (None, Some(msg)) => {
                let err = got.unwrap_err();
                assert!(err.starts_with(msg.as_str()), "{}: {err}", c.name);
            }
            _ => panic!("{}: needs exactly one of expect and error", c.name),
        }
    }
}

/// A command is a time, so the chart's timeframe cannot change a result; the chart at each
/// cut is the revealed base candles aggregated, its last bar the forming one.
#[test]
fn views_aggregate_the_revealed_candles_and_leave_results_alone() {
    for v in &fixture().views {
        let (base, candles) = (tf(&v.base), rows6(&v.candles));
        for c in &v.charts {
            let shown = aggregate(revealed(base, &candles, c.cut), base, tf(&v.tf)).unwrap();
            assert_eq!(shown, rows6(&c.candles), "{}: chart at {}", v.name, c.cut);
        }
        let got = simulate(
            base,
            &candles,
            v.start,
            v.cut,
            (0, 0),
            legacy_account(0),
            &v.commands,
        )
        .unwrap();
        assert_sim(&got, &v.expect, &v.name);
        // The entry is the close of the forming bar shown when the command was given.
        let entry_cut = v.commands[0].time();
        let chart = v.charts.iter().find(|c| c.cut == entry_cut).unwrap();
        assert_eq!(chart.candles.last().unwrap()[4], got.trades[0].entry_price);
    }
}

#[test]
fn revealed_candles_close_at_or_before_the_cut() {
    let candles: Vec<Candle> = (0..4i64)
        .map(|i| Candle {
            open_time: i * 3_600_000,
            open: 1,
            high: 1,
            low: 1,
            close: 1,
            volume: 0,
        })
        .collect();
    let h = Timeframe::H1;
    assert_eq!(revealed(h, &candles, 0).len(), 0);
    assert_eq!(revealed(h, &candles, 3_599_999).len(), 0);
    assert_eq!(revealed(h, &candles, 3_600_000).len(), 1);
    assert_eq!(revealed(h, &candles, 7_200_001).len(), 2);
    assert_eq!(revealed(h, &candles, i64::MAX).len(), 4);
}

const H: i64 = 3_600_000;
const T0: i64 = 1_700_000_000_000 - 1_700_000_000_000 % H;

fn session(n: usize) -> ReplayFile {
    let candles = (0..n as i64)
        .map(|i| Candle {
            open_time: T0 + i * H,
            open: 10_000 + i,
            high: 10_050 + i,
            low: 9_950 + i,
            close: 10_001 + i,
            volume: 7,
        })
        .collect();
    ReplayFile {
        instrument: Instrument {
            id: InstrumentId {
                source: "binance".into(),
                symbol: "BTCUSDT".into(),
            },
            base: "BTC".into(),
            quote: "USDT".into(),
            price_scale: 2,
            qty_scale: 5,
        },
        base: Timeframe::H1,
        candles,
        start: T0 + 3 * H,
        cut: T0 + n as i64 * H,
        caught_up_at: None,
        marks: Vec::new(),
        account: legacy_account(2),
        commands: vec![
            Command::Open {
                time: T0 + 3 * H,
                side: Side::Long,
                stop: 9_900,
                take: 10_300,
            },
            Command::Edit {
                time: T0 + 4 * H,
                stop: Some(9_950),
                take: None,
            },
        ],
    }
}

#[test]
fn a_file_round_trips_with_one_candle_per_line() {
    let file = session(5);
    let text = file.to_json();
    let (back, sim) = ReplayFile::from_json(text.as_bytes()).unwrap();
    assert_eq!(back, file);
    assert_eq!(sim.trades.len(), 1);
    assert!(text.starts_with("{\n  \"version\": 2,\n"), "{text}");
    assert!(text.contains("\n  \"base\": \"1h\",\n"), "{text}");
    assert!(
        text.contains(&format!("\n  \"cut\": {},\n", T0 + 5 * H)),
        "{text}"
    );
    assert!(text.contains(&format!("\n    [{T0}, 10000, 10050, 9950, 10001, 7],\n")));
    let edit = format!(
        "{{\"kind\":\"edit\",\"time\":{},\"stop\":9950}}",
        T0 + 4 * H
    );
    assert!(text.contains(&format!("\n    {edit}\n  ],\n")), "{text}");
    // Seven header lines, the commands and the candles with their brackets, the closing brace.
    assert_eq!(text.lines().count(), 7 + (2 + 2) + (5 + 2) + 1);
}

#[test]
fn a_file_that_caught_up_round_trips_its_catch_up_time() {
    let mut file = session(5);
    file.caught_up_at = Some(file.cut);
    let text = file.to_json();
    assert!(
        text.contains(&format!(
            "\n  \"cut\": {0},\n  \"caughtUpAt\": {0},\n",
            file.cut
        )),
        "{text}"
    );
    let (back, _) = ReplayFile::from_json(text.as_bytes()).unwrap();
    assert_eq!(back, file);
    assert!(!session(5).to_json().contains("caughtUpAt"));
}

#[test]
fn hash_is_sha256_of_six_little_endian_i64_per_candle() {
    assert_eq!(
        candle_hash(&[]),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let c = Candle {
        open_time: 1,
        open: 2,
        high: 3,
        low: 4,
        close: 5,
        volume: -1,
    };
    // Independent: python3 -c "import hashlib,struct;print(hashlib.sha256(struct.pack('<6q',1,2,3,4,5,-1)).hexdigest())"
    assert_eq!(
        candle_hash(&[c]),
        "d916e34d2e70caec5f17ad7b98b22eab344f94f34eb54ee0b474ef3fcda6d20f"
    );
}

#[test]
fn files_over_the_limits_are_refused() {
    let big = vec![b' '; MAX_FILE_BYTES + 1];
    assert_eq!(
        ReplayFile::from_json(&big).unwrap_err(),
        "the replay file is 32 MiB; the limit is 32 MiB"
    );

    let mut many = session(3);
    many.commands = vec![Command::Close { time: T0 + 3 * H }; MAX_COMMANDS + 1];
    let err = ReplayFile::from_json(many.to_json().as_bytes()).unwrap_err();
    let want = format!("not a replay file: at most {MAX_COMMANDS} commands");
    assert!(err.starts_with(&want), "{err}");

    let long = session(MAX_CANDLES + 1);
    let err = ReplayFile::from_json(long.to_json().as_bytes()).unwrap_err();
    let want = format!("not a replay file: at most {MAX_CANDLES} candles");
    assert!(err.starts_with(&want), "{err}");
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    let text = session(4).to_json();
    let cases = [
        (text.replace("\"1h\"", "\"7h\""), "unknown timeframe \"7h\""),
        (
            text.replace(
                &format!("\"cut\": {}", T0 + 4 * H),
                &format!("\"cut\": {}", T0 + 5 * H),
            ),
            &format!("the cut {} is not the close time of a candle", T0 + 5 * H),
        ),
        (
            text.replace("\"version\": 2,", "\"version\": 2, \"extra\": 0,"),
            "not a replay file: unknown field `extra`",
        ),
        ("\"x\"".into(), "not a replay file: invalid type"),
    ];
    for (bad, want) in &cases {
        let err = ReplayFile::from_json(bad.as_bytes()).unwrap_err();
        assert!(
            err.starts_with(want),
            "{err:?} does not start with {want:?}"
        );
    }

    let mut swapped = session(4);
    swapped.candles.swap(0, 1);
    assert_eq!(
        ReplayFile::from_json(swapped.to_json().as_bytes()).unwrap_err(),
        "candle 1: open times must go up"
    );
    let mut huge = session(4);
    huge.candles[2].high = 1 << 53;
    assert_eq!(
        ReplayFile::from_json(huge.to_json().as_bytes()).unwrap_err(),
        format!("candle 2: {} is outside ±(2^53 - 1)", 1i64 << 53)
    );
}

#[test]
fn rescaled_moves_prices_volumes_and_levels_but_no_time() {
    let file = session(4);
    let down = file.rescaled(1, 4).unwrap();
    assert_eq!(
        (down.instrument.price_scale, down.instrument.qty_scale),
        (1, 4)
    );
    // 10 001 at 2 decimals is 1000.1 at 1, rounded half away from zero: 1 000.
    assert_eq!(down.candles[0].close, 1_000);
    assert_eq!(down.candles[0].open_time, file.candles[0].open_time);
    assert_eq!(down.candles[0].volume, 1);
    assert_eq!(
        down.commands,
        vec![
            Command::Open {
                time: T0 + 3 * H,
                side: Side::Long,
                stop: 990,
                take: 1_030,
            },
            Command::Edit {
                time: T0 + 4 * H,
                stop: Some(995),
                take: None,
            },
        ]
    );
    assert_eq!(file.rescaled(2, 5).unwrap(), file);
    assert_eq!(file.rescaled(19, 5), None);
}

#[test]
fn rescaled_moves_the_prices_of_marks_but_no_time() {
    let mut file = session(4);
    let a = Anchor { t: T0, p: 10_005 };
    let b = Anchor {
        t: T0 + H,
        p: 9_994,
    };
    let note = Mark {
        time: T0 + 4 * H,
        body: MarkBody::Note { text: "x".into() },
    };
    file.marks = vec![
        Mark {
            time: T0 + 3 * H,
            body: MarkBody::Draw {
                id: "d1".into(),
                shape: Shape::Level { p: 10_015 },
                label: None,
            },
        },
        Mark {
            time: T0 + 4 * H,
            body: MarkBody::Draw {
                id: "d2".into(),
                shape: Shape::Zone {
                    a,
                    b,
                    extend_right: true,
                },
                label: Some("z".into()),
            },
        },
        note.clone(),
    ];
    let down = file.rescaled(1, 5).unwrap();
    // Half away from zero: 1001.5 -> 1002, 1000.5 -> 1001, 999.4 -> 999.
    let shapes: Vec<Shape> = down
        .marks
        .iter()
        .filter_map(|m| match &m.body {
            MarkBody::Draw { shape, .. } => Some(*shape),
            _ => None,
        })
        .collect();
    assert_eq!(
        shapes,
        [
            Shape::Level { p: 1_002 },
            Shape::Zone {
                a: Anchor { t: T0, p: 1_001 },
                b: Anchor { t: T0 + H, p: 999 },
                extend_right: true,
            },
        ]
    );
    assert_eq!(
        down.marks.iter().map(|m| m.time).collect::<Vec<_>>(),
        [T0 + 3 * H, T0 + 4 * H, T0 + 4 * H]
    );
    assert_eq!(down.marks[2], note);
    assert_eq!(file.rescaled(2, 5).unwrap(), file);
}

/// A zone that a coarser price scale would flatten onto one tick is kept one tick tall: the
/// later edge (b) moves a tick away from a, in their order, staying positive; a file whose
/// exchange changed its tick size stays openable.
#[test]
fn rescaled_keeps_a_collapsing_zone_one_tick_tall() {
    let zone = |pa: i64, pb: i64| Mark {
        time: T0 + 3 * H,
        body: MarkBody::Draw {
            id: "d1".into(),
            shape: Shape::Zone {
                a: Anchor { t: T0, p: pa },
                b: Anchor { t: T0 + H, p: pb },
                extend_right: false,
            },
            label: None,
        },
    };
    let edges = |f: &ReplayFile| match &f.marks[0].body {
        MarkBody::Draw {
            shape: Shape::Zone { a, b, .. },
            ..
        } => (a.p, b.p),
        other => panic!("{other:?}"),
    };
    let mut file = session(4);
    // 1000.1 and 1000.2 at one decimal are both 1000 (hand-rounded).
    file.marks = vec![zone(10_001, 10_002)];
    assert_eq!(edges(&file.rescaled(1, 5).unwrap()), (1_000, 1_001));
    file.marks = vec![zone(10_002, 10_001)];
    assert_eq!(edges(&file.rescaled(1, 5).unwrap()), (1_000, 999));
    // At zero decimals 0.02 and 0.01 are both 0: the edges start at one tick, and as b
    // cannot go below it, a moves up instead.
    file.marks = vec![zone(2, 1)];
    assert_eq!(edges(&file.rescaled(0, 5).unwrap()), (2, 1));
    file.marks = vec![zone(1, 2)];
    assert_eq!(edges(&file.rescaled(0, 5).unwrap()), (1, 2));
    // Edges that stay apart are as rounded.
    file.marks = vec![zone(10_000, 10_100)];
    assert_eq!(edges(&file.rescaled(1, 5).unwrap()), (1_000, 1_010));
}

/// A version 1 file opens in times on its timeframe and saves as version 2 with the same
/// trades; the version 2 text opens to the same session.
#[test]
fn a_version_1_file_saves_as_version_2_with_the_same_trades() {
    let rows: Vec<String> = (0..5i64)
        .map(|i| {
            format!(
                "[{}, {}, {}, {}, {}, 7]",
                T0 + i * H,
                100,
                102 + 5 * i,
                98,
                100 + i
            )
        })
        .collect();
    let candles: Vec<[i64; 6]> = (0..5i64)
        .map(|i| [T0 + i * H, 100, 102 + 5 * i, 98, 100 + i, 7])
        .collect();
    let sha = candle_hash(&rows6(&candles));
    let v1 = format!(
        "{{\"version\": 1, \"instrument\": {{\"source\": \"binance\", \"symbol\": \"BTCUSDT\", \"base\": \"BTC\", \"quote\": \"USDT\", \"priceScale\": 2, \"qtyScale\": 5}}, \"timeframe\": \"1h\", \"start\": 1, \"current\": 4, \"sha256\": \"{sha}\", \"commands\": [{{\"kind\": \"open\", \"bar\": 1, \"side\": \"long\", \"stop\": 90, \"take\": 115}}, {{\"kind\": \"edit\", \"bar\": 2, \"take\": 112}}], \"candles\": [{}]}}",
        rows.join(", ")
    );
    let (file, sim) = ReplayFile::from_json(v1.as_bytes()).unwrap();
    assert_eq!(
        (file.base, file.start, file.cut),
        (Timeframe::H1, T0 + 2 * H, T0 + 5 * H)
    );
    assert_eq!(
        file.commands[1],
        Command::Edit {
            time: T0 + 3 * H,
            stop: None,
            take: Some(112)
        }
    );
    // Long at 101 (bar 1); bar 2 reaches 112 but the edit applies from bar 3, which does.
    assert_eq!(sim.trades.len(), 1);
    let t = &sim.trades[0];
    assert_eq!(
        (t.entry_time, t.entry_price, t.exit_time, t.exit_price),
        (T0 + H, 101, Some(T0 + 3 * H), Some(112))
    );
    let text = file.to_json();
    assert!(text.starts_with("{\n  \"version\": 2,\n"), "{text}");
    let (again, sim2) = ReplayFile::from_json(text.as_bytes()).unwrap();
    assert_eq!(again, file);
    assert_eq!(sim2, sim);
}

#[test]
fn version_1_indices_are_checked_with_the_version_1_rules() {
    let file = session(4);
    let rows: Vec<[i64; 6]> = file
        .candles
        .iter()
        .map(|c| [c.open_time, c.open, c.high, c.low, c.close, c.volume])
        .collect();
    let v1 = |start: u32, current: u32, bar: u32| {
        serde_json::json!({
            "version": 1,
            "instrument": {"source": "binance", "symbol": "BTCUSDT", "base": "BTC", "quote": "USDT", "priceScale": 2, "qtyScale": 5},
            "timeframe": "1h", "start": start, "current": current, "sha256": candle_hash(&file.candles),
            "commands": [{"kind": "close", "bar": bar}], "candles": rows,
        })
        .to_string()
    };
    let err = |s: String| ReplayFile::from_json(s.as_bytes()).unwrap_err();
    assert_eq!(
        err(v1(1, 4, 1)),
        "start 1 and current 4 must satisfy start <= current < 4 candles"
    );
    assert_eq!(
        err(v1(1, 2, 3)),
        "command 1: bar 3 is outside the replay (1..=2)"
    );
    assert_eq!(err(v1(1, 2, 2)), "command 1: no open trade to close");
}

/// Lines of a fixture text, each ending in a newline.
fn text(lines: &[String]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The fixture's version 3 file with the fields of `name`'s case replaced.
fn changed_v3(m: &Marks, name: &str) -> serde_json::Value {
    let c = m.cases.iter().find(|c| c.name == name).unwrap();
    let mut file = m.v3.file.clone();
    let obj = file.as_object_mut().unwrap();
    for (k, v) in &c.change {
        if v.is_null() {
            obj.remove(k);
        } else {
            obj.insert(k.clone(), v.clone());
        }
    }
    file
}

fn read(v: &serde_json::Value) -> Result<(ReplayFile, Simulation), String> {
    ReplayFile::from_json(&serde_json::to_vec(v).unwrap())
}

#[test]
fn a_version_3_file_round_trips_with_its_sha256() {
    let m = fixture().marks;
    let (file, sim) = read(&m.v3.file).unwrap();
    assert_sim(&sim, &m.v3.expect, "version 3");
    assert_eq!(file.marks.len(), 6);
    assert_eq!(candle_hash(&file.candles), m.v3.file["sha256"]);
    let written = file.to_json();
    assert_eq!(written, text(&m.v3.text));
    let (back, _) = ReplayFile::from_json(written.as_bytes()).unwrap();
    assert_eq!(back, file);
}

#[test]
fn a_session_without_marks_writes_version_2_bytes() {
    let f = fixture();
    let case = f.files.iter().find(|c| c.name == f.marks.v2_case).unwrap();
    let (file, _) = read(&case.file).unwrap();
    assert!(file.marks.is_empty());
    assert_eq!(file.to_json(), text(&f.marks.v2_text));
    // A version 3 file whose marks are all gone saves as version 2, byte for byte.
    let (mut v3, _) = read(&f.marks.v3.file).unwrap();
    v3.marks.clear();
    assert_eq!(v3.to_json(), text(&f.marks.v2_text));
}

#[test]
fn version_3_files_match_the_fixture() {
    let m = fixture().marks;
    assert!(m.cases.len() >= 15);
    for c in &m.cases {
        let got = read(&changed_v3(&m, &c.name));
        match (c.marks, &c.error) {
            (Some(n), None) => {
                let (file, sim) = got.unwrap();
                assert_eq!(file.marks.len(), n, "{}", c.name);
                assert_sim(&sim, &m.v3.expect, &c.name);
            }
            // serde adds where in the text it failed; the fixture holds the message before it.
            (None, Some(msg)) => {
                let err = got.unwrap_err();
                assert!(err.starts_with(msg.as_str()), "{}: {err}", c.name);
            }
            _ => panic!("{}: needs exactly one of marks and error", c.name),
        }
    }
}

#[test]
fn version_2_with_marks_is_refused() {
    let f = fixture();
    let m = &f.marks;
    for name in [
        "a version 2 file with marks is refused",
        "a version 2 file with an empty marks list is refused",
    ] {
        let c = m.cases.iter().find(|c| c.name == name).unwrap();
        let err = read(&changed_v3(m, name)).unwrap_err();
        assert_eq!(Some(err), c.error.clone(), "{name}");
    }
    let v1 = &m.v1_with_marks;
    let mut file = f
        .files
        .iter()
        .find(|c| c.name == v1.case)
        .unwrap()
        .file
        .clone();
    file["marks"] = serde_json::json!([]);
    assert_eq!(read(&file).unwrap_err(), v1.error, "{}", v1.name);
}

#[test]
fn version_3_mark_after_cut_is_refused() {
    let m = fixture().marks;
    let name = "a version 3 mark after the cut is refused";
    let c = m.cases.iter().find(|c| c.name == name).unwrap();
    assert_eq!(Some(read(&changed_v3(&m, name)).unwrap_err()), c.error);
}

#[test]
fn marks_do_not_change_simulation() {
    let m = fixture().marks;
    let (with, sim_with) = read(&m.v3.file).unwrap();
    let mut bare = m.v3.file.clone();
    bare.as_object_mut().unwrap().remove("marks");
    bare["version"] = serde_json::json!(2);
    let (without, sim_without) = read(&bare).unwrap();
    assert_eq!(sim_with, sim_without);
    assert_eq!(with.simulate().unwrap(), without.simulate().unwrap());
    assert_eq!(
        (with.commands, with.candles),
        (without.commands, without.candles)
    );
}

#[test]
fn notes_and_labels_with_quotes_escapes_newlines_and_astral_characters_round_trip() {
    let m = fixture().marks;
    let (mut file, _) = read(&m.v3.file).unwrap();
    let odd = "a \"quote\", a \\ backslash,\na newline and \u{1F600}";
    let label = "\"\\\n\u{1F600}";
    for mark in &mut file.marks {
        match &mut mark.body {
            MarkBody::Note { text } => *text = odd.into(),
            MarkBody::Draw { label: l, .. } => *l = Some(label.into()),
            _ => {}
        }
    }
    let written = file.to_json();
    let (back, _) = ReplayFile::from_json(written.as_bytes()).unwrap();
    assert_eq!(back, file);
    assert!(
        back.marks
            .iter()
            .any(|m| m.body == MarkBody::Note { text: odd.into() })
    );
}

#[test]
fn a_file_with_2001_marks_is_refused() {
    let m = fixture().marks;
    let mut file = m.v3.file.clone();
    let start = file["start"].clone();
    let note = serde_json::json!({"kind": "note", "time": start, "text": "x"});
    file["marks"] = serde_json::Value::Array(vec![note.clone(); 2_000]);
    assert_eq!(read(&file).unwrap().0.marks.len(), 2_000);
    file["marks"] = serde_json::Value::Array(vec![note; 2_001]);
    let err = read(&file).unwrap_err();
    assert!(
        err.starts_with("not a replay file: at most 2000 marks"),
        "{err}"
    );
}

#[test]
fn a_file_with_marks_twice_is_refused() {
    let m = fixture().marks;
    let text = serde_json::to_string(&m.v3.file).unwrap();
    let twice = text.replacen("\"marks\":", "\"marks\":[],\"marks\":", 1);
    assert_ne!(twice, text);
    let err = ReplayFile::from_json(twice.as_bytes()).unwrap_err();
    assert!(
        err.starts_with("not a replay file: duplicate field `marks`"),
        "{err}"
    );
}

#[test]
fn a_version_1_file_with_null_marks_is_refused() {
    let f = fixture();
    let v1 = &f.marks.v1_with_marks;
    let mut file = f
        .files
        .iter()
        .find(|c| c.name == v1.case)
        .unwrap()
        .file
        .clone();
    file["marks"] = serde_json::Value::Null;
    assert_eq!(read(&file).unwrap_err(), v1.error);
}

/// The order cases (those whose expectation has `free`): every field of the trades, the
/// statistics in R and in money, the position, pending and cancelled orders, free funds.
#[test]
fn simulates_order_fixture_cases() {
    let cases = fixture().cases;
    let orders: Vec<&Case> = cases
        .iter()
        .filter(|c| c.account.is_some() || c.scales != (0, 0))
        .collect();
    assert!(orders.len() >= 9, "{}", orders.len());
    for c in orders {
        let account = c.account.unwrap_or(legacy_account(c.scales.0));
        let got = simulate(
            tf(&c.base),
            &candles(&c.candles),
            c.start,
            c.cut,
            c.scales,
            account,
            &c.commands,
        );
        match (&c.expect, &c.error) {
            (Some(want), None) => {
                assert!(want.get("free").is_some(), "{}: list every field", c.name);
                assert_sim(&got.unwrap(), want, &c.name);
            }
            (None, Some(msg)) => assert_eq!(got.unwrap_err(), *msg, "{}", c.name),
            _ => panic!("{}: needs exactly one of expect and error", c.name),
        }
    }
}

const V4_CASE: &str = "a version 4 file: an account and orders, modified, cancelled and protected, the take cleared, closed by hand";

fn v4_file() -> serde_json::Value {
    fixture()
        .files
        .into_iter()
        .find(|c| c.name == V4_CASE)
        .unwrap()
        .file
}

#[test]
fn v4_file_round_trips() {
    let (file, sim) = read(&v4_file()).unwrap();
    assert_eq!(
        file.account,
        Account {
            balance: 10_000,
            fee_ppm: 1_000
        }
    );
    assert_eq!(file.commands.len(), 8);
    let text = file.to_json();
    assert!(text.starts_with("{\n  \"version\": 4,\n"), "{text}");
    assert!(
        text.contains("\n  \"account\": {\"balance\":10000,\"feePpm\":1000},\n"),
        "{text}"
    );
    assert!(
        text.contains(
            "\n    {\"kind\":\"order\",\"time\":3600000,\"id\":2,\"side\":\"buy\",\"type\":\"limit\",\"qty\":10,\"price\":95},\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\n    {\"kind\":\"protect\",\"time\":14400000,\"noTake\":true},\n"),
        "{text}"
    );
    let (back, sim2) = ReplayFile::from_json(text.as_bytes()).unwrap();
    assert_eq!(back, file);
    assert_eq!(sim2, sim);
    // A legacy session written again keeps its version: nothing in it needs version 4.
    assert!(session(4).to_json().starts_with("{\n  \"version\": 2,\n"));
    // The same session with another account needs version 4 to keep it.
    let mut paid = session(4);
    paid.account.fee_ppm = 1_000;
    let text = paid.to_json();
    assert!(text.starts_with("{\n  \"version\": 4,\n"), "{text}");
    assert_eq!(ReplayFile::from_json(text.as_bytes()).unwrap().0, paid);
}

/// What each version may hold: the account only in version 4 and there it is required, the
/// order commands only in version 4, and an account must be valid.
#[test]
fn version_4_files_are_checked() {
    let change = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut file = v4_file();
        f(&mut file);
        read(&file).unwrap_err()
    };
    assert_eq!(
        change(&|f| {
            f.as_object_mut().unwrap().remove("account");
        }),
        "a version 4 file needs an account"
    );
    let f = fixture();
    let v2 = f
        .files
        .iter()
        .find(|c| c.name == f.marks.v2_case)
        .unwrap()
        .file
        .clone();
    let mut with_account = v2.clone();
    with_account["account"] = serde_json::json!({"balance": 10000, "feePpm": 0});
    assert_eq!(
        read(&with_account).unwrap_err(),
        "a version 2 file has no account; an account needs version 4"
    );
    let mut with_order = v2.clone();
    let time = with_order["start"].clone();
    with_order["commands"] = serde_json::json!([{"kind": "cancel", "time": time, "id": 1}]);
    assert_eq!(
        read(&with_order).unwrap_err(),
        "command 1: a version 2 file has only open, edit and close commands; cancel needs version 4"
    );
    assert_eq!(
        change(&|f| f["account"]["balance"] = serde_json::json!(-5)),
        "the account balance must be above 0, not -5"
    );
    assert_eq!(
        change(&|f| f["account"]["balance"] = serde_json::json!(1i64 << 53)),
        format!("the account balance {} is above 2^53 - 1", 1i64 << 53)
    );
    assert_eq!(
        change(&|f| f["account"]["feePpm"] = serde_json::json!(200_000)),
        "the account fee 200000 ppm is above 100000 ppm (10 %)"
    );
    assert!(
        change(&|f| f["account"]["fee"] = serde_json::json!(1))
            .starts_with("not a replay file: unknown field `fee`")
    );
}

/// Every version 1 to 3 fixture opens with the legacy account (10 000 quote, fee 0) and gives
/// the R it gave before orders existed.
#[test]
fn legacy_files_keep_r() {
    let f = fixture();
    let r_of = |v: &serde_json::Value| -> Vec<f64> {
        v["trades"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["r"].as_f64().unwrap())
            .collect()
    };
    let same = |got: &Simulation, want: &serde_json::Value, name: &str| {
        let rs: Vec<f64> = got.trades.iter().map(|t| t.r).collect();
        let want_rs = r_of(want);
        assert_eq!(rs.len(), want_rs.len(), "{name}");
        for (g, w) in rs.iter().zip(&want_rs) {
            assert!(close(*g, *w), "{name}: r {g} != {w}");
        }
        let total = want["stats"]["totalR"].as_f64().unwrap();
        assert!(close(got.stats.total_r, total), "{name}: total R");
    };
    let mut seen = 0;
    for c in f
        .files
        .iter()
        .filter(|c| c.file["version"].as_u64() < Some(4))
    {
        let Some(want) = &c.expect else { continue };
        let (file, sim) = read(&c.file).unwrap();
        assert_eq!(
            file.account,
            legacy_account(file.instrument.price_scale),
            "{}",
            c.name
        );
        assert_eq!(file.account.fee_ppm, 0);
        same(&sim, want, &c.name);
        seen += 1;
    }
    let (file, sim) = read(&f.marks.v3.file).unwrap();
    assert_eq!(file.account, legacy_account(file.instrument.price_scale));
    same(&sim, &f.marks.v3.expect, "version 3");
    // The cases of legacy commands, as a version 2 file would hold them.
    for c in f.cases.iter().filter(|c| c.account.is_none()) {
        let Some(want) = &c.expect else { continue };
        let got = simulate(
            tf(&c.base),
            &candles(&c.candles),
            c.start,
            c.cut,
            c.scales,
            legacy_account(c.scales.0),
            &c.commands,
        )
        .unwrap();
        same(&got, want, &c.name);
        seen += 1;
    }
    assert!(seen >= 20, "{seen}");
    // The legacy account is 10 000 in quote price ticks.
    assert_eq!(legacy_account(2).balance, 1_000_000);
    assert_eq!(legacy_account(0).fee_ppm, 0);
}

#[test]
fn rescaled_moves_qty_and_balance() {
    let (file, _) = read(&v4_file()).unwrap();
    let up = file.rescaled(2, 3).unwrap();
    assert_eq!(up.account.balance, 1_000_000);
    assert_eq!(up.account.fee_ppm, 1_000);
    assert_eq!(
        up.commands[1],
        Command::Order {
            time: 3_600_000,
            id: 2,
            side: OrderSide::Buy,
            kind: OrderType::Limit,
            qty: 10_000,
            price: Some(9_500),
            stop: None,
            take: None,
        }
    );
    assert_eq!(
        up.commands[0],
        Command::Order {
            time: 3_600_000,
            id: 1,
            side: OrderSide::Buy,
            kind: OrderType::Market,
            qty: 10_000,
            price: None,
            stop: Some(9_000),
            take: None,
        }
    );
    assert_eq!(
        up.commands[3],
        Command::Modify {
            time: 7_200_000,
            id: 3,
            price: Some(9_700),
            qty: None,
        }
    );
    assert_eq!(
        up.commands[5],
        Command::Protect {
            time: 10_800_000,
            stop: Some(9_500),
            take: Some(11_000),
            no_take: false,
        }
    );
    // The same trade in finer ticks: R and money scale with them.
    let (sim, up_sim) = (file.simulate().unwrap(), up.simulate().unwrap());
    assert!(close(sim.trades[0].r, up_sim.trades[0].r));
    assert_eq!(up_sim.trades[0].qty, 15_000);
    // 90 quote gained minus 3.06 of fees: 86.94, which is 87 at 0 decimals and 8 694 at 2.
    assert_eq!(up_sim.trades[0].pnl, 8_694);
    assert_eq!(up.rescaled(0, 0).unwrap(), file);
    // 5 quantity ticks at 1 decimal less: 0.5 rounds half away from zero to 1.
    let mut q = file.clone();
    q.instrument.qty_scale = 1;
    let down = q.rescaled(0, 0).unwrap();
    assert!(matches!(down.commands[2], Command::Order { qty: 1, .. }));
    // Not representable: a balance of 10 000 at 18 decimals overflows.
    assert_eq!(file.rescaled(18, 0), None);
}

/// A gap at an absurd price can move money past ±(2^53 - 1); the session is refused with
/// the value named rather than shown cut off.
#[test]
fn money_outside_the_safe_range_is_refused() {
    let m = 60_000;
    let far = (1i64 << 52) + 1;
    // A short of 1 000 at 10 with its stop at 20; the next candle opens at 2^52 + 1, so the
    // stop fills there: a loss of 1 000 × (2^52 + 1 - 10), past 2^53.
    let rows = [[m, 10, 10, 10, 10], [2 * m, far, far, far, far]];
    let cmds = [Command::Order {
        time: 2 * m,
        id: 1,
        side: OrderSide::Sell,
        kind: OrderType::Market,
        qty: 1_000,
        price: None,
        stop: Some(20),
        take: None,
    }];
    let account = Account {
        balance: 1_000_000,
        fee_ppm: 0,
    };
    let err = simulate(
        Timeframe::M1,
        &candles(&rows),
        2 * m,
        3 * m,
        (0, 0),
        account,
        &cmds,
    )
    .unwrap_err();
    let loss = -1_000 * (far - 10);
    assert_eq!(
        err,
        format!("the P&L of trade 1 ({loss}) is outside ±(2^53 - 1)")
    );
}

/// Binance lays 3d candles on a grid of the pair's own (counted from its first daily candle),
/// not on the epoch grid `Timeframe::bucket_start` assumes. These are the open times of three
/// BTCUSDT 3d candles as `api/v3/klines` returned them on 2026-12-06: day numbers 20785, 20788
/// and 20791, all 1 modulo 3. A file the app writes from such a session reads back and
/// re-simulates to the same numbers; a candle off the file's own 3-day grid is refused.
#[test]
fn a_3d_file_of_a_pair_off_the_epoch_grid_reads_back() {
    const BTCUSDT_3D: [i64; 3] = [1_795_824_000_000, 1_796_083_200_000, 1_796_342_400_000];
    const D3_MS: i64 = 3 * 24 * 3_600_000;
    assert!(BTCUSDT_3D.iter().all(|t| t % D3_MS != 0));
    let candle = |open_time| Candle {
        open_time,
        open: 100,
        high: 110,
        low: 90,
        close: 105,
        volume: 1,
    };
    let file = ReplayFile {
        instrument: Instrument {
            id: InstrumentId {
                source: "binance".into(),
                symbol: "BTCUSDT".into(),
            },
            base: "BTC".into(),
            quote: "USDT".into(),
            price_scale: 2,
            qty_scale: 5,
        },
        base: Timeframe::D3,
        start: BTCUSDT_3D[1],
        cut: BTCUSDT_3D[2],
        candles: BTCUSDT_3D.iter().map(|&t| candle(t)).collect(),
        // Opens at the close of candle 0 (105), takes profit on candle 1 (high 110).
        commands: vec![Command::Open {
            time: BTCUSDT_3D[1],
            side: Side::Long,
            stop: 80,
            take: 108,
        }],
        caught_up_at: None,
        marks: Vec::new(),
        account: legacy_account(2),
    };
    let sim = file.simulate().unwrap();
    assert_eq!(sim.trades.len(), 1);
    // The trade is dated by the pair's own candles, not by the epoch's 3d buckets.
    assert_eq!(
        (sim.trades[0].entry_time, sim.trades[0].exit_time),
        (BTCUSDT_3D[0], Some(BTCUSDT_3D[1]))
    );
    let (read, again) = ReplayFile::from_json(file.to_json().as_bytes()).unwrap();
    assert_eq!(read.candles, file.candles);
    assert_eq!(again, sim);

    // A candle a day off the first one's grid, or off midnight, is not a 3d candle of it.
    for (shift, at) in [
        (24 * 3_600_000, 1_796_169_600_000_i64),
        (1, 1_796_083_200_001),
    ] {
        let mut bad = file.clone();
        bad.candles[1].open_time += shift;
        bad.candles.truncate(2);
        bad.cut = bad.start;
        bad.commands.clear();
        let err = ReplayFile::from_json(bad.to_json().as_bytes()).unwrap_err();
        assert_eq!(
            err,
            format!("candle 1: open time {at} is not on the 3d grid")
        );
    }
}
