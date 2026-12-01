//! Session marks in the engine's replay: taken at the cut, shown in the state, carried by the
//! file and by a re-base, and the indicators they switch on.

use std::sync::Arc;

use sandchart_core::marks::{
    MarkBody, MarksView, ParamValue, Shape, ViewDrawing, ViewIndicator, ViewNote,
};
use sandchart_core::replay::ReplayFile;
use sandchart_core::{Anchor, Candle, Instrument, InstrumentId, Timeframe};
use sandchart_engine::{Engine, EngineError, Until};
use sandchart_indicators::SeriesData;
use sandchart_store::Store;

const DAY: i64 = 86_400_000;
const T0: i64 = 1_700_000_000_000 / DAY * DAY;
const H: i64 = 3_600_000;
const Q: i64 = 900_000;
const TF: Timeframe = Timeframe::H1;
/// Hourly bars in the cache, all closed at the engine's clock.
const BARS: i64 = 600;

fn id() -> InstrumentId {
    InstrumentId {
        source: "binance".into(),
        symbol: "BTCUSDT".into(),
    }
}

/// Bar `i` opens at `T0 + i h` and closes at 10 000 + i, with a range of ±50 around it.
fn bar(i: i64) -> Candle {
    let p = 10_000 + i;
    Candle {
        open_time: T0 + i * H,
        open: p,
        high: p + 50,
        low: p - 50,
        close: p,
        volume: 7,
    }
}

/// The four 15m candles of hour `i`, which aggregate to `bar(i)`.
fn quarters(i: i64) -> [Candle; 4] {
    let b = bar(i);
    let q = |k: i64, high: i64, low: i64| Candle {
        open_time: b.open_time + k * Q,
        open: b.close,
        high,
        low,
        close: b.close,
        volume: 2,
    };
    [
        q(0, b.high, b.close),
        q(1, b.close, b.low),
        q(2, b.close, b.close),
        q(3, b.close, b.close),
    ]
}

fn instrument(price_scale: u8) -> Instrument {
    Instrument {
        id: id(),
        base: "BTC".into(),
        quote: "USDT".into(),
        price_scale,
        qty_scale: 5,
    }
}

fn open_engine() -> (Engine, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("sandchart.db")).unwrap();
    store.upsert_instruments(&[instrument(2)]).unwrap();
    let candles: Vec<Candle> = (0..BARS).map(bar).collect();
    store.upsert_candles(&id(), TF, &candles).unwrap();
    let qs: Vec<Candle> = (0..BARS).flat_map(quarters).collect();
    store.upsert_candles(&id(), Timeframe::M15, &qs).unwrap();
    drop(store);
    let engine =
        Engine::open_with_clock(dir.path(), None, vec![], Arc::new(|| T0 + BARS * H)).unwrap();
    (engine, dir)
}

fn replay_err<T: std::fmt::Debug>(r: Result<T, EngineError>) -> String {
    match r {
        Err(EngineError::Replay(m) | EngineError::Indicator(m)) => m,
        other => panic!("expected a replay or indicator error, got {other:?}"),
    }
}

fn level(p: i64) -> MarkBody {
    MarkBody::Draw {
        id: String::new(),
        shape: Shape::Level { p },
        label: None,
    }
}

fn note(text: &str) -> MarkBody {
    MarkBody::Note { text: text.into() }
}

fn sma(period: i64) -> MarkBody {
    MarkBody::IndicatorOn {
        id: String::new(),
        module: "builtin.sma".into(),
        params: vec![("period".into(), ParamValue::Int(period))],
    }
}

fn marks(engine: &Engine) -> MarksView {
    engine.replay_state(TF, 0, 0).unwrap().marks
}

#[tokio::test]
async fn mark_is_taken_only_at_the_cut_and_gets_an_id() {
    let (engine, _dir) = open_engine();
    assert_eq!(
        replay_err(engine.replay_mark(note("x")).await),
        "no replay is open"
    );
    let start = engine
        .replay_start(&id(), TF, T0 + 550 * H)
        .await
        .unwrap()
        .cut;
    // Whatever id the caller passes, the engine gives the next one.
    let passed = MarkBody::Draw {
        id: "mine".into(),
        shape: Shape::Level { p: 10_000 },
        label: Some("support".into()),
    };
    assert_eq!(engine.replay_mark(passed).await.unwrap(), Some("d1".into()));
    assert_eq!(engine.replay_mark(note("first")).await.unwrap(), None);
    engine.replay_step(2).await.unwrap();
    let cut = start + 2 * H;
    assert_eq!(
        engine.replay_mark(level(10_100)).await.unwrap(),
        Some("d2".into())
    );
    assert_eq!(engine.replay_mark(sma(3)).await.unwrap(), Some("i1".into()));
    let erase = MarkBody::Erase { id: "d1".into() };
    assert_eq!(engine.replay_mark(erase.clone()).await.unwrap(), None);
    // The engine's checks: a removed id, and an anchor on a bar not revealed yet.
    assert_eq!(
        replay_err(engine.replay_mark(erase).await),
        "no drawing d1 to erase"
    );
    let ahead = MarkBody::Draw {
        id: String::new(),
        shape: Shape::Trend {
            a: Anchor {
                t: bar(550).open_time,
                p: 10_000,
            },
            b: Anchor {
                t: bar(553).open_time,
                p: 10_100,
            },
            extend_right: false,
        },
        label: None,
    };
    assert_eq!(
        replay_err(engine.replay_mark(ahead).await),
        format!(
            "point b: the candle at {} closes at {}, after the mark's time {cut}",
            bar(553).open_time,
            bar(553).open_time + H
        )
    );
    // Every mark carries the cut it was made at.
    assert_eq!(
        marks(&engine),
        MarksView {
            drawings: vec![ViewDrawing {
                id: "d2".into(),
                shape: Shape::Level { p: 10_100 },
                label: None,
                since: cut,
            }],
            notes: vec![ViewNote {
                time: start,
                text: "first".into(),
            }],
            indicators: vec![ViewIndicator {
                id: "i1".into(),
                module: "builtin.sma".into(),
                params: vec![("period".into(), ParamValue::Int(3))],
                since: cut,
            }],
        }
    );
}

#[tokio::test]
async fn a_mark_changes_no_trade() {
    let (engine, _dir) = open_engine();
    let st = engine.replay_start(&id(), TF, T0 + 550 * H).await.unwrap();
    engine
        .replay_command(sandchart_core::replay::Command::Open {
            time: st.cut,
            side: sandchart_core::Side::Long,
            stop: 9_000,
            take: 11_000,
        })
        .unwrap();
    engine.replay_step(3).await.unwrap();
    let before = engine.replay_state(TF, 0, 0).unwrap();
    engine.replay_mark(level(10_500)).await.unwrap();
    let after = engine.replay_state(TF, 0, 0).unwrap();
    assert_eq!((after.trades, after.stats), (before.trades, before.stats));
}

#[tokio::test]
async fn marks_are_refused_after_catching_up() {
    // A file saved after its session caught up: its backtest is finished.
    let (engine, _dir) = open_engine();
    let mut file = file_at(2);
    file.caught_up_at = Some(file.cut);
    engine.replay_open(file.to_json().as_bytes()).unwrap();
    assert_eq!(
        replay_err(engine.replay_mark(note("late")).await),
        "the replay has caught up with real time, so its backtest is finished: it takes no marks"
    );
}

#[tokio::test]
async fn state_shows_marks_at_the_cut() {
    let (engine, _dir) = open_engine();
    let start = engine
        .replay_start(&id(), TF, T0 + 550 * H)
        .await
        .unwrap()
        .cut;
    assert_eq!(marks(&engine), MarksView::default(), "no marks yet");
    engine.replay_mark(level(10_000)).await.unwrap();
    engine.replay_step(1).await.unwrap();
    engine.replay_mark(note("after one bar")).await.unwrap();
    engine
        .replay_mark(MarkBody::Erase { id: "d1".into() })
        .await
        .unwrap();
    let view = MarksView {
        drawings: vec![],
        notes: vec![ViewNote {
            time: start + H,
            text: "after one bar".into(),
        }],
        indicators: vec![],
    };
    assert_eq!(marks(&engine), view);
    // Every timeframe shows the same marks.
    assert_eq!(
        engine.replay_state(Timeframe::H4, 0, 0).unwrap().marks,
        view
    );
}

#[tokio::test]
async fn export_and_open_round_trip_marks() {
    let (engine, _dir) = open_engine();
    engine.replay_start(&id(), TF, T0 + 550 * H).await.unwrap();
    // The legacy account: a version 4 file holds any other.
    engine
        .replay_set_account(sandchart_core::replay::legacy_account(2))
        .unwrap();
    engine.replay_mark(level(10_000)).await.unwrap();
    engine.replay_step(2).await.unwrap();
    engine
        .replay_mark(note("a \"quoted\"\nnote"))
        .await
        .unwrap();
    engine.replay_mark(sma(5)).await.unwrap();
    let state = engine.replay_state(TF, 0, 0).unwrap();
    let bytes = engine.replay_export().unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(text.starts_with("{\n  \"version\": 3,"), "{text}");

    let (other, _odir) = open_engine();
    let opened = other.replay_open(&bytes).unwrap();
    assert_eq!(opened.marks, state.marks);
    assert_eq!(other.replay_export().unwrap(), bytes);
}

#[tokio::test]
async fn export_without_marks_is_version_2() {
    let (engine, _dir) = open_engine();
    engine.replay_start(&id(), TF, T0 + 550 * H).await.unwrap();
    // The legacy account: a version 4 file holds any other.
    engine
        .replay_set_account(sandchart_core::replay::legacy_account(2))
        .unwrap();
    engine.replay_step(2).await.unwrap();
    let text = String::from_utf8(engine.replay_export().unwrap()).unwrap();
    assert!(text.starts_with("{\n  \"version\": 2,"), "{text}");
    assert!(!text.contains("\"marks\""), "{text}");
}

#[tokio::test]
async fn rebase_with_marks_that_do_not_fit_is_refused_and_keeps_the_session() {
    let (engine, _dir) = open_engine();
    // A 15m session that starts on an hour's close.
    engine
        .replay_start(&id(), Timeframe::M15, quarters(550)[3].open_time)
        .await
        .unwrap();
    engine.replay_step(4).await.unwrap();
    // Anchored on a quarter that does not open an hour.
    let trend = MarkBody::Draw {
        id: String::new(),
        shape: Shape::Trend {
            a: Anchor {
                t: quarters(550)[1].open_time,
                p: 10_000,
            },
            b: Anchor {
                t: quarters(551)[0].open_time,
                p: 10_100,
            },
            extend_right: false,
        },
        label: None,
    };
    engine.replay_mark(trend).await.unwrap();
    let before = engine.replay_state(Timeframe::M15, 0, 0).unwrap();
    assert_eq!(
        replay_err(engine.replay_set_base(TF).await),
        format!(
            "the replay cannot step 1h candles: mark 1: point a: {} is not the open time of a candle",
            quarters(550)[1].open_time
        )
    );
    assert_eq!(engine.replay_state(Timeframe::M15, 0, 0).unwrap(), before);

    // Marks that fit keep their times on the new base.
    let (engine, _dir) = open_engine();
    engine
        .replay_start(&id(), Timeframe::M15, quarters(550)[3].open_time)
        .await
        .unwrap();
    engine.replay_step(4).await.unwrap();
    engine.replay_mark(level(10_000)).await.unwrap();
    let st = engine.replay_set_base(TF).await.unwrap();
    assert_eq!(st.marks.drawings[0].since, T0 + 552 * H);
    // A mark at a quarter's close does not fit hours.
    engine.replay_set_base(Timeframe::M15).await.unwrap();
    engine.replay_step(1).await.unwrap();
    engine.replay_mark(note("a quarter in")).await.unwrap();
    engine.replay_step(3).await.unwrap();
    assert_eq!(
        replay_err(engine.replay_set_base(TF).await),
        format!(
            "the replay cannot step 1h candles: mark 2: time {} is not the close time of a candle",
            T0 + 552 * H + Q
        )
    );
}

/// A file of bars 550..555 at `price_scale` decimals (`bar` is at 2), started at bar 550's close.
fn file_at(price_scale: u8) -> ReplayFile {
    let k = 10i64.pow(u32::from(price_scale)) / 100;
    let candles = (550..555)
        .map(|i| {
            let c = bar(i);
            Candle {
                open: c.open * k,
                high: c.high * k,
                low: c.low * k,
                close: c.close * k,
                ..c
            }
        })
        .collect();
    ReplayFile {
        account: sandchart_core::replay::legacy_account(price_scale),
        instrument: instrument(price_scale),
        base: TF,
        candles,
        start: T0 + 551 * H,
        cut: T0 + 555 * H,
        commands: Vec::new(),
        caught_up_at: None,
        marks: Vec::new(),
    }
}

#[tokio::test]
async fn open_keeps_a_zone_that_a_coarser_tick_flattens_one_tick_tall() {
    let (engine, _dir) = open_engine();
    let zone = |p_a: i64, p_b: i64| sandchart_core::marks::Mark {
        time: T0 + 551 * H,
        body: MarkBody::Draw {
            id: "d1".into(),
            shape: Shape::Zone {
                a: Anchor {
                    t: bar(550).open_time,
                    p: p_a,
                },
                b: Anchor {
                    t: bar(550).open_time,
                    p: p_b,
                },
                extend_right: true,
            },
            label: None,
        },
    };
    let shape = |a: i64, b: i64| Shape::Zone {
        a: Anchor {
            t: bar(550).open_time,
            p: a,
        },
        b: Anchor {
            t: bar(550).open_time,
            p: b,
        },
        extend_right: true,
    };
    // At 4 decimals the zone is 1/100 of a stored tick high: both edges round to 100.00, and
    // the zone opens one tick tall.
    let mut file = file_at(4);
    file.marks = vec![zone(1_000_001, 1_000_002)];
    let st = engine.replay_open(file.to_json().as_bytes()).unwrap();
    assert_eq!(st.marks.drawings[0].shape, shape(10_000, 10_001));
    // A zone that keeps two prices opens as rounded.
    file.marks = vec![zone(1_000_000, 1_010_000)];
    let st = engine.replay_open(file.to_json().as_bytes()).unwrap();
    assert_eq!(st.marks.drawings[0].shape, shape(10_000, 10_100));
}

#[tokio::test]
async fn open_refuses_a_file_whose_mark_does_not_fit_the_stored_scale() {
    let (engine, _dir) = open_engine();
    // One decimal in the file, two in the store: a level near 2^53 / 10 leaves the range.
    let mut file = file_at(2);
    file.instrument = instrument(1);
    for c in &mut file.candles {
        (c.open, c.high, c.low, c.close) = (c.open / 10, c.high / 10, c.low / 10, c.close / 10);
    }
    file.marks = vec![sandchart_core::marks::Mark {
        time: T0 + 551 * H,
        body: MarkBody::Draw {
            id: "d1".into(),
            shape: Shape::Level {
                p: 900_719_925_474_100,
            },
            label: None,
        },
    }];
    ReplayFile::from_json(file.to_json().as_bytes()).unwrap();
    assert_eq!(
        replay_err(engine.replay_open(file.to_json().as_bytes())),
        "at the stored price scale 2: mark 1: price 9007199254741000 is outside ±(2^53 - 1)"
    );
    assert!(engine.replay_state(TF, 0, 0).is_err(), "nothing was opened");
}

#[tokio::test]
async fn indicator_on_with_bad_params_is_refused_before_it_is_stored() {
    let (engine, _dir) = open_engine();
    engine.replay_start(&id(), TF, T0 + 550 * H).await.unwrap();
    let on = |module: &str, params: Vec<(String, ParamValue)>| MarkBody::IndicatorOn {
        id: String::new(),
        module: module.into(),
        params,
    };
    assert_eq!(
        replay_err(engine.replay_mark(on("builtin.nope", vec![])).await),
        "no indicator \"builtin.nope\""
    );
    assert_eq!(
        replay_err(
            engine
                .replay_mark(on(
                    "builtin.sma",
                    vec![("period".into(), ParamValue::Int(0))]
                ))
                .await
        ),
        "parameter \"period\" of builtin.sma: the integer 0 does not fit an integer in 1..=1000"
    );
    assert_eq!(
        replay_err(
            engine
                .replay_mark(on(
                    "builtin.sma",
                    vec![("length".into(), ParamValue::Int(3))]
                ))
                .await
        ),
        "builtin.sma has no parameter \"length\"; its parameters are: period, source"
    );
    assert_eq!(
        replay_err(
            engine
                .replay_mark(on(
                    "builtin.sma",
                    vec![
                        ("period".into(), ParamValue::Int(3)),
                        ("period".into(), ParamValue::Int(4)),
                    ]
                ))
                .await
        ),
        "parameter \"period\" is given twice; give it once"
    );
    assert_eq!(marks(&engine), MarksView::default(), "nothing was stored");
    assert_eq!(engine.replay_mark(sma(3)).await.unwrap(), Some("i1".into()));
}

/// The values of one result's series, as `(series id, values)`.
fn values(r: &sandchart_engine::InstanceResult) -> Vec<(String, Vec<f64>)> {
    r.result
        .as_ref()
        .unwrap()
        .series
        .iter()
        .map(|s| match &s.data {
            SeriesData::Values(v) => (s.id.clone(), v.clone()),
            SeriesData::Markers(_) => panic!("an SMA has no markers"),
        })
        .collect()
}

#[tokio::test]
async fn mark_indicators_compute_over_revealed_bars_only() {
    // Two files equal up to the cut; after it the second one's bars are far off.
    let calm = {
        let mut f = file_at(2);
        f.candles = (540..600).map(bar).collect();
        f.cut = T0 + 556 * H;
        f
    };
    let mut wild = calm.clone();
    for c in wild
        .candles
        .iter_mut()
        .filter(|c| c.open_time >= T0 + 556 * H)
    {
        *c = Candle {
            open: 90_000,
            high: 99_000,
            low: 80_000,
            close: 95_000,
            ..*c
        };
    }
    let mut runs = Vec::new();
    for file in [calm, wild] {
        let (engine, _dir) = open_engine();
        engine.replay_open(file.to_json().as_bytes()).unwrap();
        assert!(
            engine
                .replay_mark_indicators(TF, 0)
                .await
                .unwrap()
                .is_empty()
        );
        engine.replay_mark(sma(3)).await.unwrap();
        engine.replay_mark(sma(2)).await.unwrap();
        engine
            .replay_mark(MarkBody::IndicatorOff { id: "i2".into() })
            .await
            .unwrap();
        let hourly = engine.replay_mark_indicators(TF, 0).await.unwrap();
        let four = engine
            .replay_mark_indicators(Timeframe::H4, 0)
            .await
            .unwrap();
        let from = engine
            .replay_mark_indicators(TF, T0 + 554 * H)
            .await
            .unwrap();
        runs.push((hourly, four, from));
    }
    // NaN before the first full window: compared as text.
    assert_eq!(format!("{:?}", runs[0]), format!("{:?}", runs[1]));
    let (hourly, four, from) = &runs[0];
    // Only i1 is on; one value per revealed bar (540..=555), the last the mean of 553..=555.
    assert_eq!(hourly.len(), 1);
    assert_eq!(hourly[0].instance, "i1");
    let v = &values(&hourly[0])[0].1;
    assert_eq!(v.len(), 16);
    assert!((v[15] - 105.54).abs() < 1e-9, "{v:?}");
    assert_eq!(
        values(&four[0])[0].1.len(),
        4,
        "4h bars 540, 544, 548 and 552"
    );
    assert_eq!(from[0].result.as_ref().unwrap().first_time, T0 + 554 * H);
    assert_eq!(values(&from[0])[0].1.len(), 2);
}

#[tokio::test]
async fn touch_until_accepts_a_session_drawing_id() {
    // The step loop itself is covered in the engine's unit tests; here an unknown session
    // id falls through to the owner's drawings.
    let (engine, _dir) = open_engine();
    engine.replay_start(&id(), TF, T0 + 550 * H).await.unwrap();
    let msg = replay_err(
        engine
            .replay_step_until(
                Some(Until::Touch {
                    drawing: "d1".into(),
                }),
                5,
            )
            .await,
    );
    assert_eq!(msg, "drawing d1 does not exist");
}
