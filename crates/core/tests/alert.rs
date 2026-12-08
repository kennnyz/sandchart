//! Alert levels, the firing rule and validation against `fixtures/alerts.json`, which the
//! browser mock's copy of the rule runs too, so the two cannot drift apart.

use sandchart_core::Candle;
use sandchart_core::InstrumentId;
use sandchart_core::alert::{
    Alert, AlertKind, Direction, Level, Update, Watch, fires, touches, validate, zone_touch,
};
use sandchart_core::drawing::{Anchor, DrawingBody};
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
struct WatchCase {
    name: String,
    body: DrawingBody,
    watch: Option<Watch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatchFireCase {
    name: String,
    body: DrawingBody,
    direction: Direction,
    same_stream: bool,
    prev: Update,
    cur: Update,
    fired: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatchTouchCase {
    name: String,
    body: DrawingBody,
    bar: Bar,
    prev_close: Option<i64>,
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
    watches: Vec<WatchCase>,
    watch_fires: Vec<WatchFireCase>,
    watch_touches: Vec<WatchTouchCase>,
    log_levels: Vec<LevelCase>,
    log_watches: Vec<WatchCase>,
}

fn candle(b: Bar) -> Candle {
    Candle {
        open_time: b.open_time,
        open: b.open,
        high: b.high,
        low: b.low,
        close: b.close,
        volume: 0,
    }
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

#[test]
fn watches_match_the_fixture() {
    let f = fixture();
    assert!(f.watches.len() >= 8);
    for c in f.watches {
        assert_eq!(Watch::of_drawing(&c.body), c.watch, "{}", c.name);
    }
    assert!(f.watch_fires.len() >= 7);
    for c in f.watch_fires {
        let w = Watch::of_drawing(&c.body).unwrap();
        let got = w.fires(c.direction, &c.prev, &c.cur, c.same_stream);
        assert_eq!(got, c.fired, "{}", c.name);
    }
    assert!(f.watch_touches.len() >= 5);
    for c in f.watch_touches {
        let w = Watch::of_drawing(&c.body).unwrap();
        assert_eq!(w.touch(&candle(c.bar), c.prev_close), c.touch, "{}", c.name);
    }
}

#[test]
fn log_lines_match_the_fixture() {
    let f = fixture();
    assert!(f.log_levels.len() >= 15);
    for c in f.log_levels {
        assert_eq!(c.level.at(c.t), c.value, "{}", c.name);
    }
    assert!(f.log_watches.len() >= 3);
    for c in f.log_watches {
        assert_eq!(Watch::of_drawing(&c.body), c.watch, "{}", c.name);
    }
}

/// The design's example: anchors 20 000 and 100 000. Halfway the log line is at 44 721, the
/// linear one at 60 000. An `above` alert on the log line fires when the price passes the
/// line as drawn on the log scale.
#[test]
fn an_alert_on_a_log_line_fires_at_the_drawn_line() {
    let line = |log| Level::Line {
        a: Anchor { t: 0, p: 20_000 },
        b: Anchor {
            t: 1_000,
            p: 100_000,
        },
        extend_left: false,
        extend_right: false,
        log,
    };
    let update = |t, close| Update {
        t,
        open_time: 500,
        high: close,
        low: 44_000,
        close,
    };
    let (prev, cur) = (update(499, 44_600), update(500, 44_730));
    assert_eq!(
        fires(Direction::Above, &line(true), &prev, &cur, true),
        Some(44_730)
    );
    assert_eq!(
        fires(Direction::Above, &line(false), &prev, &cur, true),
        None
    );
    // Below: from over the log level at 499 (44 649) to under it at 500 (44 721). The linear
    // line is near 60 000 there, so the price was never over it.
    let (high, low) = (update(499, 44_800), update(500, 44_700));
    assert_eq!(
        fires(Direction::Below, &line(true), &high, &low, true),
        Some(44_700)
    );
    assert_eq!(
        fires(Direction::Below, &line(false), &high, &low, true),
        None
    );
    // Cross fires both ways on the log line, at the same prices.
    for (from, to, at) in [(&prev, &cur, 44_730), (&high, &low, 44_700)] {
        assert_eq!(
            fires(Direction::Cross, &line(true), from, to, true),
            Some(at)
        );
        assert_eq!(fires(Direction::Cross, &line(false), from, to, true), None);
    }
}
