//! Alert levels, the firing rule and validation against `fixtures/alerts.json`, which the
//! browser mock's copy of the rule runs too, so the two cannot drift apart.

use sandchart_core::Candle;
use sandchart_core::InstrumentId;
use sandchart_core::alert::{
    Alert, AlertKind, Direction, Level, Update, fires, touches, validate, zone_touch,
};
use sandchart_core::drawing::Anchor;
use serde::Deserialize;

#[derive(Deserialize)]
struct LevelCase {
    name: String,
    level: Level,
    t: i64,
    value: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FireCase {
    name: String,
    direction: Direction,
    level: Level,
    same_stream: bool,
    prev: Update,
    cur: Update,
    fired: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bar {
    open_time: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TouchCase {
    name: String,
    level: Level,
    bar: Bar,
    prev_close: Option<i64>,
    touches: bool,
}

#[derive(Deserialize)]
struct AnchorCase {
    t: i64,
    p: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ZoneTouchCase {
    name: String,
    a: AnchorCase,
    b: AnchorCase,
    extend_right: bool,
    bar: Bar,
    touch: Option<i64>,
}

#[derive(Deserialize)]
struct Input {
    id: String,
    kind: AlertKind,
    direction: Direction,
}

#[derive(Deserialize)]
struct ValidationCase {
    name: String,
    alert: Input,
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    levels: Vec<LevelCase>,
    fires: Vec<FireCase>,
    invalid: Vec<ValidationCase>,
    valid: Vec<ValidationCase>,
    touches: Vec<TouchCase>,
    zone_touches: Vec<ZoneTouchCase>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/alerts.json")).unwrap()
}

fn alert(i: Input) -> Alert {
    Alert {
        id: i.id,
        instrument: InstrumentId {
            source: "binance".into(),
            symbol: "BTCUSDT".into(),
        },
        price_scale: 2,
        kind: i.kind,
        direction: i.direction,
        active: true,
        created_at: 0,
        triggered_at: None,
        triggered_price: None,
    }
}

#[test]
fn levels_match_the_fixture() {
    let cases = fixture().levels;
    assert!(cases.len() >= 15);
    for c in cases {
        assert_eq!(c.level.at(c.t), c.value, "{}", c.name);
    }
}

#[test]
fn firing_matches_the_fixture() {
    let cases = fixture().fires;
    assert!(cases.len() >= 25);
    for c in cases {
        let got = fires(c.direction, &c.level, &c.prev, &c.cur, c.same_stream);
        assert_eq!(got, c.fired, "{}", c.name);
    }
}

#[test]
fn touches_match_the_fixture() {
    let cases = fixture().touches;
    assert!(cases.len() >= 14);
    for c in cases {
        let b = c.bar;
        let bar = Candle {
            open_time: b.open_time,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: 0,
        };
        assert_eq!(
            touches(&c.level, &bar, c.prev_close),
            c.touches,
            "{}",
            c.name
        );
    }
}

#[test]
fn zone_touch_matches_the_fixture() {
    let cases = fixture().zone_touches;
    assert!(cases.len() >= 14);
    for c in cases {
        let b = c.bar;
        let bar = Candle {
            open_time: b.open_time,
            open: b.open,
            high: b.high,
            low: b.low,
            close: b.close,
            volume: 0,
        };
        let anchor = |a: AnchorCase| Anchor { t: a.t, p: a.p };
        assert_eq!(
            zone_touch(anchor(c.a), anchor(c.b), c.extend_right, &bar),
            c.touch,
            "{}",
            c.name
        );
    }
}

#[test]
fn validation_matches_the_fixture() {
    let f = fixture();
    for c in f.invalid {
        let err = validate(&alert(c.alert)).unwrap_err();
        assert_eq!(Some(err), c.error, "{}", c.name);
    }
    for c in f.valid {
        assert_eq!(c.error, None, "{}", c.name);
        assert_eq!(validate(&alert(c.alert)), Ok(()), "{}", c.name);
    }
}
