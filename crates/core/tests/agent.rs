//! Index prices, bar labels and volume ratios of anonymized sessions, against
//! `fixtures/agent.json`. Its expected values were worked out by hand, not with this code.

use sandchart_core::agent::{Anon, INDEX_SCALE, Round, SummaryBar, bar_summary};
use sandchart_core::{Candle, Timeframe};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IndexCase {
    ref_ticks: i64,
    ticks: i64,
    index: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicksCase {
    ref_ticks: i64,
    index: i64,
    down: i64,
    up: i64,
    nearest: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RangeCase {
    ref_ticks: i64,
    index: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LabelCase {
    base: String,
    start: i64,
    open_time: i64,
    label: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BarNumberCase {
    base: String,
    start: i64,
    open_time: i64,
    bar: i64,
}

#[derive(Deserialize)]
struct BarOpenOutCase {
    base: String,
    start: i64,
    bar: i64,
}

#[derive(Deserialize)]
struct VolumeCase {
    mean: i64,
    v: i64,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IsoCase {
    open_time: i64,
    iso: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SummaryCase {
    price_scale: u8,
    qty_scale: u8,
    candles: Vec<CandleCase>,
    bars: Vec<BarCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CandleCase {
    open_time: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    volume: i64,
}

#[derive(Deserialize)]
struct BarCase {
    label: String,
    open: String,
    high: String,
    low: String,
    close: String,
    volume: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    iso_times: Vec<IsoCase>,
    summary: SummaryCase,
    index: Vec<IndexCase>,
    ticks: Vec<TicksCase>,
    ticks_out_of_range: Vec<RangeCase>,
    labels: Vec<LabelCase>,
    volume: Vec<VolumeCase>,
    bar_numbers: Vec<BarNumberCase>,
    bar_opens_out_of_range: Vec<BarOpenOutCase>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/agent.json")).unwrap()
}

fn anon(ref_ticks: i64) -> Anon {
    Anon::new(ref_ticks, 0, Timeframe::H4, 1).unwrap()
}

#[test]
fn index_matches_fixture() {
    assert_eq!(INDEX_SCALE, 4);
    for c in fixture().index {
        assert_eq!(
            anon(c.ref_ticks).index(c.ticks),
            c.index,
            "ref {} ticks {}",
            c.ref_ticks,
            c.ticks
        );
    }
}

#[test]
fn ticks_matches_fixture() {
    for c in fixture().ticks {
        let a = anon(c.ref_ticks);
        let at = |r| a.ticks(c.index, r).unwrap();
        let what = format!("ref {} index {}", c.ref_ticks, c.index);
        assert_eq!(at(Round::Down), c.down, "down, {what}");
        assert_eq!(at(Round::Up), c.up, "up, {what}");
        assert_eq!(at(Round::Nearest), c.nearest, "nearest, {what}");
    }
    for c in fixture().ticks_out_of_range {
        let err = anon(c.ref_ticks)
            .ticks(c.index, Round::Nearest)
            .unwrap_err();
        assert_eq!(err, "the level is outside the price range of this session");
    }
}

#[test]
fn round_trip_within_one_tick() {
    // One index unit is ref/10^6 ticks, so the way back is off by at most half of it
    // (rounded up), and by one tick when that is below one.
    for c in fixture().index {
        let a = anon(c.ref_ticks);
        let back = a.ticks(a.index(c.ticks), Round::Nearest).unwrap();
        let bound = ((c.ref_ticks + 1_999_999) / 2_000_000).max(1);
        assert!(
            (back - c.ticks).abs() <= bound,
            "ref {} ticks {} came back as {back}",
            c.ref_ticks,
            c.ticks
        );
    }
}

#[test]
fn label_matches_fixture() {
    for c in fixture().labels {
        let base = Timeframe::from_code(&c.base).unwrap();
        let a = Anon::new(100, c.start, base, 1).unwrap();
        assert_eq!(a.label(c.open_time), c.label, "base {}", c.base);
    }
}

#[test]
fn bar_numbers_and_their_open_times_match_fixture() {
    for c in fixture().bar_numbers {
        let base = Timeframe::from_code(&c.base).unwrap();
        let a = Anon::new(100, c.start, base, 1).unwrap();
        assert_eq!(
            a.bar_number(c.open_time),
            c.bar,
            "base {} at {}",
            c.base,
            c.open_time
        );
        assert_eq!(
            a.bar_open(c.bar),
            Some(c.open_time),
            "base {} bar {}",
            c.base,
            c.bar
        );
    }
    for c in fixture().bar_opens_out_of_range {
        let base = Timeframe::from_code(&c.base).unwrap();
        let a = Anon::new(100, c.start, base, 1).unwrap();
        assert_eq!(a.bar_open(c.bar), None, "base {} bar {}", c.base, c.bar);
    }
}

#[test]
fn volume_matches_fixture() {
    for c in fixture().volume {
        let a = Anon::new(100, 0, Timeframe::H4, c.mean).unwrap();
        assert_eq!(a.volume(c.v), c.text, "mean {} v {}", c.mean, c.v);
        // The indicators of a session read the same hundredths as numbers.
        let hundredths: i64 = c.text.replace('.', "").parse().unwrap();
        assert_eq!(
            a.volume_hundredths(c.v),
            hundredths,
            "mean {} v {}",
            c.mean,
            c.v
        );
    }
}

#[test]
fn new_refuses_zero_reference() {
    let price = "the reference price of an anonymized session must be above zero";
    let volume = "the mean volume of an anonymized session must be above zero";
    assert_eq!(Anon::new(0, 0, Timeframe::H4, 1), Err(price.into()));
    assert_eq!(Anon::new(-5, 0, Timeframe::H4, 1), Err(price.into()));
    assert_eq!(Anon::new(100, 0, Timeframe::H4, 0), Err(volume.into()));
    assert_eq!(Anon::new(100, 0, Timeframe::H4, -1), Err(volume.into()));
    assert!(Anon::new(100, 0, Timeframe::H4, 1).is_ok());
}

fn candle(open_time: i64, p: i64, volume: i64) -> Candle {
    Candle {
        open_time,
        open: p,
        high: p + 10,
        low: p - 10,
        close: p + 5,
        volume,
    }
}

fn run(candles: &[Candle], n: usize) -> Vec<SummaryBar> {
    bar_summary(candles, n, 2, 3, None)
}

#[test]
fn summary_takes_last_n() {
    let h4 = 14_400_000;
    let candles: Vec<Candle> = (0..5).map(|i| candle(i * h4, 1000 + i * 100, 1)).collect();
    let last2 = run(&candles, 2);
    assert_eq!(last2.len(), 2);
    assert_eq!(last2[0].open, "13.00");
    assert_eq!(last2[1].open, "14.00");
    // More than the slice holds returns the whole slice, oldest first.
    let all = run(&candles, 50);
    assert_eq!(all.len(), 5);
    assert_eq!(all[0].open, "10.00");
    // Above 200 is clamped to 200.
    let many: Vec<Candle> = (0..250).map(|i| candle(i * h4, 1000 + i, 1)).collect();
    let capped = run(&many, 1000);
    assert_eq!(capped.len(), 200);
    assert_eq!(capped[0].open, "10.50");
    assert!(run(&candles, 0).is_empty());
}

#[test]
fn summary_of_empty_is_empty() {
    assert!(run(&[], 10).is_empty());
    let a = anon(100);
    assert!(bar_summary(&[], 10, 2, 3, Some(&a)).is_empty());
}

#[test]
fn summary_plain_matches_fixture() {
    let f = fixture();
    let s = f.summary;
    let candles: Vec<Candle> = s
        .candles
        .iter()
        .map(|c| Candle {
            open_time: c.open_time,
            open: c.open,
            high: c.high,
            low: c.low,
            close: c.close,
            volume: c.volume,
        })
        .collect();
    let bars = bar_summary(&candles, 10, s.price_scale, s.qty_scale, None);
    assert_eq!(bars.len(), s.bars.len());
    for (got, want) in bars.iter().zip(&s.bars) {
        let got = (
            &got.label,
            &got.open,
            &got.high,
            &got.low,
            &got.close,
            &got.volume,
        );
        let want = (
            &want.label,
            &want.open,
            &want.high,
            &want.low,
            &want.close,
            &want.volume,
        );
        assert_eq!(got, want);
    }
    for c in f.iso_times {
        let bars = run(&[candle(c.open_time, 1000, 1)], 1);
        assert_eq!(bars[0].label, c.iso);
    }
}

#[test]
fn summary_anon_hides_times_and_prices() {
    // 2026-06-01T08:00Z, a real price of 61443.01 and a distinctive volume.
    let start = 1_780_300_800_000;
    let h4 = 14_400_000;
    let a = Anon::new(6_144_301, start, Timeframe::H4, 1000).unwrap();
    let candles: Vec<Candle> = (0..6)
        .map(|i| Candle {
            open_time: start + i * h4,
            open: 6_144_301,
            high: 6_144_301 + 5000 * i,
            low: 6_144_301 - 100,
            close: 6_144_301 + 77,
            volume: 1370,
        })
        .collect();
    let bars = bar_summary(&candles, 6, 2, 3, Some(&a));
    assert_eq!(bars.len(), 6);
    assert_eq!(bars[0].open, "100.0000");
    assert_eq!(bars[0].label, "bar 1, Mon 08:00 UTC");
    assert_eq!(bars[0].volume, "1.37");
    for b in &bars {
        for field in [&b.label, &b.open, &b.high, &b.low, &b.close, &b.volume] {
            for secret in ["61443", "6144301", "2026"] {
                assert!(!field.contains(secret), "{secret} leaked in {field}");
            }
        }
    }
}

#[test]
fn summary_anon_of_fewer_bars_keeps_the_newest() {
    let start = 1_780_300_800_000; // 2026-06-01T08:00Z, a Monday
    let h4 = 14_400_000;
    let a = Anon::new(6_144_301, start, Timeframe::H4, 1000).unwrap();
    let candles: Vec<Candle> = (0..6)
        .map(|i| Candle {
            open_time: start + i * h4,
            open: 6_144_301,
            high: 6_144_301 + 5000 * i,
            low: 6_144_301 - 100,
            close: 6_144_301 + 77,
            volume: 1370,
        })
        .collect();
    let bars = bar_summary(&candles, 2, 2, 3, Some(&a));
    let got: Vec<(&str, &str)> = bars
        .iter()
        .map(|b| (b.label.as_str(), b.high.as_str()))
        .collect();
    // Highs 61643.01 and 61693.01 against the reference 61443.01, computed by hand.
    assert_eq!(
        got,
        [
            ("bar 5, Tue 00:00 UTC", "100.3255"),
            ("bar 6, Tue 04:00 UTC", "100.4069")
        ]
    );
}
