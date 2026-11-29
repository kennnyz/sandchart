//! `simulate` and the replay file against the hand-written cases in `fixtures/replay.json`,
//! which the UI mock's TEST-ONLY copy is checked against too.

use sandchart_core::aggregate::aggregate;
use sandchart_core::marks::{Mark, MarkBody, Shape};
use sandchart_core::replay::{
    Command, MAX_CANDLES, MAX_COMMANDS, MAX_FILE_BYTES, ReplayFile, Simulation, Stats, Trade,
    candle_hash, revealed, simulate,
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
    expect: Option<Simulation>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct FileCase {
    name: String,
    file: serde_json::Value,
    expect: Option<Simulation>,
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
    expect: Simulation,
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
    expect: Simulation,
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

fn assert_trade(got: &Trade, want: &Trade, name: &str) {
    assert!(close(got.r, want.r), "{name}: r {} != {}", got.r, want.r);
    assert_eq!(
        Trade { r: 0.0, ..*got },
        Trade { r: 0.0, ..*want },
        "{name}"
    );
}

fn assert_stats(got: &Stats, want: &Stats, name: &str) {
    let pairs = [
        ("winRate", got.win_rate, want.win_rate),
        ("totalR", got.total_r, want.total_r),
        ("averageR", got.average_r, want.average_r),
        ("maxDrawdownR", got.max_drawdown_r, want.max_drawdown_r),
    ];
    for (field, g, w) in pairs {
        assert!(close(g, w), "{name}: {field} {g} != {w}");
    }
    match (got.profit_factor, want.profit_factor) {
        (Some(g), Some(w)) => assert!(close(g, w), "{name}: profitFactor {g} != {w}"),
        (g, w) => assert_eq!(g, w, "{name}: profitFactor"),
    }
    assert_eq!(
        (got.count, got.wins, got.losses, got.longest_losing_streak),
        (
            want.count,
            want.wins,
            want.losses,
            want.longest_losing_streak
        ),
        "{name}"
    );
}

fn assert_sim(got: &Simulation, want: &Simulation, name: &str) {
    assert_eq!(got.trades.len(), want.trades.len(), "{name}: trade count");
    for (g, w) in got.trades.iter().zip(&want.trades) {
        assert_trade(g, w, name);
    }
    assert_stats(&got.stats, &want.stats, name);
}

#[test]
fn simulate_matches_the_fixture() {
    let cases = fixture().cases;
    assert!(cases.len() >= 15);
    for c in &cases {
        let got = simulate(
            tf(&c.base),
            &candles(&c.candles),
            c.start,
            c.cut,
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
        let got = simulate(base, &candles, v.start, v.cut, &v.commands).unwrap();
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
    let t = sim.trades[0];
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
