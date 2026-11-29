//! Publishing the replay session to the `agent_sessions` table.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use sandchart_core::replay::{Command, candle_hash, revealed};
use sandchart_core::{Candle, Instrument, InstrumentId, Side, Timeframe};
use sandchart_engine::{Engine, EngineError};
use sandchart_store::Store;

const H: i64 = 3_600_000;
const T0: i64 = 1_700_000_000_000 / 86_400_000 * 86_400_000;
const BARS: i64 = 100;
const TF: Timeframe = Timeframe::H1;

fn id() -> InstrumentId {
    InstrumentId {
        source: "binance".into(),
        symbol: "BTCUSDT".into(),
    }
}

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

fn engine_with_clock(clock: Clock) -> (Engine, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("sandchart.db")).unwrap();
    store
        .upsert_instruments(&[Instrument {
            id: id(),
            base: "BTC".into(),
            quote: "USDT".into(),
            price_scale: 2,
            qty_scale: 5,
        }])
        .unwrap();
    let candles: Vec<Candle> = (0..BARS).map(bar).collect();
    store.upsert_candles(&id(), TF, &candles).unwrap();
    drop(store);
    let engine = Engine::open_with_clock(dir.path(), None, vec![], clock).unwrap();
    (engine, dir)
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

fn engine() -> (Engine, tempfile::TempDir) {
    engine_with_clock(Arc::new(|| T0 + BARS * H))
}

fn open_long(cut: i64) -> Command {
    Command::Open {
        time: cut,
        side: Side::Long,
        stop: 9_000,
        take: 99_000,
    }
}

#[tokio::test]
async fn publish_writes_cut_commands_and_hash() {
    let (engine, _dir) = engine();
    let st = engine.replay_start(&id(), TF, T0 + 50 * H).await.unwrap();
    engine.replay_command(open_long(st.cut)).unwrap();
    engine.agent_publish("a", true, false).await.unwrap();

    let rows = engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!((row.id.as_str(), row.instrument.clone()), ("a", id()));
    assert_eq!((row.price_scale, row.base), (2, TF));
    assert_eq!((row.start, row.cut), (st.cut, st.cut));
    assert_eq!(row.commands, vec![open_long(st.cut)]);
    assert!(row.anonymize && !row.allow_short && row.active);
    let all: Vec<Candle> = (0..BARS).map(bar).collect();
    // From bar 50, the one that closes at the start, through the cut: no context.
    assert_eq!(row.candle_hash, candle_hash(&all[50..51]));
    assert_ne!(row.candle_hash, candle_hash(revealed(TF, &all, st.cut)));
}

#[tokio::test]
async fn publish_after_step_updates_the_same_row() {
    let (engine, _dir) = engine();
    let st = engine.replay_start(&id(), TF, T0 + 50 * H).await.unwrap();
    engine.agent_publish("a", false, false).await.unwrap();
    let before = engine.agent_sessions().await.unwrap().remove(0);
    engine.replay_step(3).await.unwrap();
    engine.agent_publish("a", false, false).await.unwrap();
    let rows = engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].cut, st.cut + 3 * H);
    assert_eq!(rows[0].start, st.cut);
    assert_ne!(rows[0].candle_hash, before.candle_hash);
}

#[tokio::test]
async fn two_ids_do_not_overwrite_each_other() {
    let (engine, _dir) = engine();
    let st = engine.replay_start(&id(), TF, T0 + 50 * H).await.unwrap();
    engine.agent_publish("a", false, false).await.unwrap();
    engine.replay_step(2).await.unwrap();
    engine.agent_publish("b", true, true).await.unwrap();
    let rows = engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 2);
    let get = |n: &str| rows.iter().find(|r| r.id == n).unwrap();
    assert_eq!(get("a").cut, st.cut);
    assert_eq!(get("b").cut, st.cut + 2 * H);
    assert!(get("b").anonymize && get("b").allow_short);

    engine.agent_end("a").await.unwrap();
    let rows = engine.agent_sessions().await.unwrap();
    assert!(!rows.iter().find(|r| r.id == "a").unwrap().active);
    assert!(rows.iter().find(|r| r.id == "b").unwrap().active);
}

#[tokio::test]
async fn publish_without_a_session_is_an_error() {
    let (engine, _dir) = engine();
    assert!(matches!(
        engine.agent_publish("a", false, false).await,
        Err(EngineError::Replay(m)) if m == "no replay is open"
    ));
    assert!(engine.agent_sessions().await.unwrap().is_empty());
}

#[tokio::test]
async fn updated_at_increases_on_every_publish() {
    let now = Arc::new(AtomicI64::new(T0 + BARS * H));
    let clock = Arc::clone(&now);
    let (engine, _dir) = engine_with_clock(Arc::new(move || clock.load(Ordering::SeqCst)));
    engine.replay_start(&id(), TF, T0 + 50 * H).await.unwrap();
    let mut seen = Vec::new();
    for _ in 0..3 {
        engine.agent_publish("a", false, false).await.unwrap();
        seen.push(engine.agent_sessions().await.unwrap()[0].updated_at);
    }
    assert_eq!(
        seen,
        vec![T0 + BARS * H, T0 + BARS * H + 1, T0 + BARS * H + 2]
    );
    engine.agent_end("a").await.unwrap();
    assert_eq!(
        engine.agent_sessions().await.unwrap()[0].updated_at,
        T0 + BARS * H + 3
    );
    // A clock that moved on wins over the counter.
    now.store(T0 + BARS * H + 1000, Ordering::SeqCst);
    engine.agent_publish("a", false, false).await.unwrap();
    assert_eq!(
        engine.agent_sessions().await.unwrap()[0].updated_at,
        T0 + BARS * H + 1000
    );
}

#[tokio::test]
async fn publish_after_end_reactivates_the_row() {
    let (engine, _dir) = engine();
    engine.replay_start(&id(), TF, T0 + 50 * H).await.unwrap();
    engine.agent_publish("a", false, false).await.unwrap();
    engine.agent_end("a").await.unwrap();
    assert!(!engine.agent_sessions().await.unwrap()[0].active);
    engine.agent_publish("a", false, false).await.unwrap();
    assert!(engine.agent_sessions().await.unwrap()[0].active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_publishes_leave_the_newest_state() {
    let (engine, _dir) = engine();
    let engine = Arc::new(engine);
    let st = engine.replay_start(&id(), TF, T0 + 20 * H).await.unwrap();
    let tasks: Vec<_> = (0..20)
        .map(|_| {
            let e = Arc::clone(&engine);
            tokio::spawn(async move {
                e.replay_step(1).await.unwrap();
                e.agent_publish("a", false, false).await.unwrap();
            })
        })
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
    let rows = engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    // The clock is frozen, so the 20 stamps are base..base+19 and the newest is kept.
    assert_eq!(row.updated_at, T0 + BARS * H + 19);
    // The row is one whole snapshot: its hash belongs to its own cut.
    let all: Vec<Candle> = (0..BARS).map(bar).collect();
    assert_eq!(
        row.candle_hash,
        candle_hash(&revealed(TF, &all, row.cut)[20..])
    );
    assert!(row.cut > st.cut && row.cut <= st.cut + 20 * H);
}
