//! `aggregate` against the hand-written cases in `fixtures/replay.json` (section
//! `aggregates`), which the UI mock's TEST-ONLY copy is checked against too.

use sandchart_core::aggregate::aggregate;
use sandchart_core::{Candle, Timeframe};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    name: String,
    base: String,
    tf: String,
    candles: Vec<[i64; 6]>,
    expect: Option<Vec<[i64; 6]>>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Split {
    name: String,
    base: String,
    lower: String,
    candle: [i64; 6],
    expect: Vec<[i64; 6]>,
}

#[derive(Deserialize)]
struct Rebase {
    splits: Vec<Split>,
}

#[derive(Deserialize)]
struct Fixture {
    aggregates: Vec<Case>,
    rebase: Rebase,
}

fn candles(rows: &[[i64; 6]]) -> Vec<Candle> {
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

#[test]
fn aggregate_matches_the_fixture() {
    let fixture: Fixture = serde_json::from_str(include_str!("fixtures/replay.json")).unwrap();
    assert!(fixture.aggregates.len() >= 8);
    for c in &fixture.aggregates {
        let got = aggregate(&candles(&c.candles), tf(&c.base), tf(&c.tf));
        match (&c.expect, &c.error) {
            (Some(want), None) => assert_eq!(got.unwrap(), candles(want), "{}", c.name),
            (None, Some(msg)) => assert_eq!(got.unwrap_err(), *msg, "{}", c.name),
            _ => panic!("{}: needs exactly one of expect and error", c.name),
        }
    }
}

/// The browser mock splits a candle into lower ones on a re-base (`mockSplit`); the
/// fixture's splits must aggregate back to exactly that candle here.
#[test]
fn fixture_splits_aggregate_back_to_their_candle() {
    let fixture: Fixture = serde_json::from_str(include_str!("fixtures/replay.json")).unwrap();
    assert!(fixture.rebase.splits.len() >= 2);
    for c in &fixture.rebase.splits {
        let got = aggregate(&candles(&c.expect), tf(&c.lower), tf(&c.base)).unwrap();
        assert_eq!(got, candles(&[c.candle]), "{}", c.name);
    }
}

/// 15m candles over two hours, built by hand from hourly OHLCV the way Binance splits an
/// hour, aggregate to exactly those hours.
#[test]
fn quarter_hours_aggregate_to_the_hours_they_were_split_from() {
    let hours = [
        [
            1_795_752_000_000,
            6_150_010,
            6_180_000,
            6_145_000,
            6_177_735,
            51_234,
        ],
        [
            1_795_755_600_000,
            6_177_735,
            6_179_000,
            6_160_000,
            6_161_200,
            40_000,
        ],
    ];
    let quarters = [
        // First hour: open, high in the second quarter, low in the third, close in the last.
        [
            1_795_752_000_000,
            6_150_010,
            6_160_000,
            6_149_000,
            6_158_000,
            10_000,
        ],
        [
            1_795_752_900_000,
            6_158_000,
            6_180_000,
            6_150_000,
            6_170_000,
            20_000,
        ],
        [
            1_795_753_800_000,
            6_170_000,
            6_171_000,
            6_145_000,
            6_160_000,
            11_000,
        ],
        [
            1_795_754_700_000,
            6_160_000,
            6_178_000,
            6_159_000,
            6_177_735,
            10_234,
        ],
        [
            1_795_755_600_000,
            6_177_735,
            6_179_000,
            6_170_000,
            6_171_000,
            10_000,
        ],
        [
            1_795_756_500_000,
            6_171_000,
            6_172_000,
            6_160_000,
            6_165_000,
            10_000,
        ],
        [
            1_795_757_400_000,
            6_165_000,
            6_168_000,
            6_161_000,
            6_162_000,
            10_000,
        ],
        [
            1_795_758_300_000,
            6_162_000,
            6_166_000,
            6_161_000,
            6_161_200,
            10_000,
        ],
    ];
    assert_eq!(
        aggregate(&candles(&quarters), Timeframe::M15, Timeframe::H1).unwrap(),
        candles(&hours)
    );
    // Every prefix (a forming hour) aggregates to the hours so far, the last one partial.
    let partial = aggregate(&candles(&quarters[..6]), Timeframe::M15, Timeframe::H1).unwrap();
    assert_eq!(partial[0], candles(&hours)[0]);
    assert_eq!(
        partial[1],
        candles(&[[
            1_795_755_600_000,
            6_177_735,
            6_179_000,
            6_160_000,
            6_165_000,
            20_000
        ]])[0]
    );
}

#[test]
fn which_timeframes_build_from_which() {
    use Timeframe::*;
    let ok = [
        (M1, M1),
        (M1, M3),
        (M1, Mn1),
        (M3, M15),
        (M15, H1),
        (M30, H4),
        (H1, D1),
        (H8, D1),
        (H8, W1),
        (H12, W1),
        (D1, W1),
        (D1, Mn1),
        (H4, Mn1),
        (W1, W1),
        (Mn1, Mn1),
    ];
    let refused = [
        (M5, M3),
        (H1, M15),
        (M3, M5),
        (H4, H6),
        (D3, W1),
        (D3, Mn1),
        (W1, Mn1),
        (Mn1, W1),
        (W1, D3),
        (D1, D3),
        (H1, D3),
        (M1, D3),
        (D1, H12),
    ];
    for (base, tf) in ok {
        assert!(tf.builds_from(base), "{} from {}", tf.code(), base.code());
    }
    for (base, tf) in refused {
        assert!(!tf.builds_from(base), "{} from {}", tf.code(), base.code());
    }
}

/// Known defect: a first bucket that misses its first base candles is stamped with the
/// bucket's start like a whole one, so a replay whose context starts inside a higher
/// timeframe's bucket shows a bar with the wrong open, range and volume as a full bar
/// (only the last bucket is reported as partial). Asserts today's result; a fix that drops
/// or marks the incomplete first bucket changes the first expected candle.
#[test]
fn known_defect_an_incomplete_first_bucket_is_stamped_as_a_whole_bar() {
    const M15: i64 = 900_000;
    const H: i64 = 3_600_000;
    // The hour 10:00 lacks its first two 15m candles; the hour 11:00 is whole.
    let base = candles(&[
        [10 * H + 2 * M15, 130, 140, 120, 125, 3],
        [10 * H + 3 * M15, 125, 150, 110, 145, 4],
        [11 * H, 145, 160, 140, 150, 1],
        [11 * H + M15, 150, 155, 145, 152, 1],
        [11 * H + 2 * M15, 152, 158, 150, 155, 1],
        [11 * H + 3 * M15, 155, 170, 150, 165, 1],
    ]);
    let got = aggregate(&base, Timeframe::M15, Timeframe::H1).unwrap();
    assert_eq!(
        got,
        candles(&[
            // Opens "at 10:00" with the 10:30 open and half the hour's volume.
            [10 * H, 130, 150, 110, 145, 7],
            [11 * H, 145, 170, 140, 165, 4],
        ])
    );
}
