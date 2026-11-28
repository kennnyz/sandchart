//! Index prices, bar labels and volume ratios of anonymized sessions, against
//! `fixtures/agent.json`. Its expected values were worked out by hand, not with this code.

use sandchart_core::Timeframe;
use sandchart_core::agent::{Anon, INDEX_SCALE, Round};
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
struct VolumeCase {
    mean: i64,
    v: i64,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    index: Vec<IndexCase>,
    ticks: Vec<TicksCase>,
    ticks_out_of_range: Vec<RangeCase>,
    labels: Vec<LabelCase>,
    volume: Vec<VolumeCase>,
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
        assert!(err.contains("range"), "{err}");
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
fn volume_matches_fixture() {
    for c in fixture().volume {
        let a = Anon::new(100, 0, Timeframe::H4, c.mean).unwrap();
        assert_eq!(a.volume(c.v), c.text, "mean {} v {}", c.mean, c.v);
    }
}

#[test]
fn new_refuses_zero_reference() {
    assert!(Anon::new(0, 0, Timeframe::H4, 1).is_err());
    assert!(Anon::new(-5, 0, Timeframe::H4, 1).is_err());
    assert!(Anon::new(100, 0, Timeframe::H4, 0).is_err());
    assert!(Anon::new(100, 0, Timeframe::H4, -1).is_err());
    assert!(Anon::new(100, 0, Timeframe::H4, 1).is_ok());
}
