//! Following an agent's session: two engines on one temp data folder, the app's (opened
//! like the app) following what the agent's (opened like the MCP server) publishes.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::BoxStream;
use sandchart_core::replay::{Command, ExitReason};
use sandchart_core::{Candle, Instrument, InstrumentId, Side, Timeframe};
use sandchart_data::{LiveCandle, Provider, ProviderError};
use tokio::sync::broadcast;
use tokio::time::{Instant, sleep, sleep_until};

use super::{FOLLOW_CHECK, FOLLOW_STALE, FollowEvent};
use crate::{Engine, EngineError, ReplayState, lock};

const H: i64 = 3_600_000;
const T0: i64 = 1_700_000_000_000 / 86_400_000 * 86_400_000;
const TF: Timeframe = Timeframe::H1;
/// Hourly bars in the cache at the start of every test.
const BARS: i64 = 100;
/// The bar the agent's replay starts at.
const FIRST: i64 = 50;
const FAILED: &str = "cannot show the agent's session: its candles differ from this cache";
const REFUSED: &str = "this replay follows an agent's session; disconnect to use it yourself";

fn id() -> InstrumentId {
    InstrumentId {
        source: "binance".into(),
        symbol: "BTCUSDT".into(),
    }
}

fn bar(i: i64) -> Candle {
    let p = 10_000 + i * 3 % 17;
    Candle {
        open_time: T0 + i * H,
        open: p,
        high: p + 50,
        low: p - 50,
        close: p + 1,
        volume: 7 + i,
    }
}

fn bars(from: i64, to: i64) -> Vec<Candle> {
    (from..to).map(bar).collect()
}

/// The cut after bar `i` closed.
fn cut_after(i: i64) -> i64 {
    T0 + (i + 1) * H
}

/// A provider that is never reachable: the agent's session is live (it reads newer candles
/// from the cache), and a follower must never ask it for anything.
#[derive(Default)]
struct Offline {
    calls: AtomicUsize,
}

#[async_trait]
impl Provider for Offline {
    fn source(&self) -> &str {
        "binance"
    }

    async fn instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(ProviderError::Network("offline in tests".into()))
    }

    async fn history(
        &self,
        _inst: &Instrument,
        _tf: Timeframe,
        _end_before: Option<i64>,
        _limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(ProviderError::Network("offline in tests".into()))
    }

    fn live(
        &self,
        _inst: &Instrument,
        _tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        Box::pin(futures::stream::empty())
    }
}

/// A provider that serves `bars` as history: what the exchange has, the cache may lack.
struct Serves {
    bars: Vec<Candle>,
}

#[async_trait]
impl Provider for Serves {
    fn source(&self) -> &str {
        "binance"
    }

    async fn instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        Err(ProviderError::Network("not in these tests".into()))
    }

    async fn history(
        &self,
        _inst: &Instrument,
        _tf: Timeframe,
        end_before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        let end = end_before.unwrap_or(i64::MAX);
        let before: Vec<Candle> = self
            .bars
            .iter()
            .copied()
            .filter(|c| c.open_time < end)
            .collect();
        Ok(before[before.len().saturating_sub(usize::from(limit))..].to_vec())
    }

    fn live(
        &self,
        _inst: &Instrument,
        _tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        Box::pin(futures::stream::empty())
    }
}

struct Setup {
    /// The desktop app's engine, which follows.
    app: Arc<Engine>,
    /// The MCP server's engine, which writes the row.
    agent: Engine,
    app_provider: Arc<Offline>,
    now: Arc<AtomicI64>,
    _dir: tempfile::TempDir,
}

impl Setup {
    /// Stores `candles` through a third connection, as another process would.
    fn store(&self, candles: &[Candle]) {
        let mut store =
            sandchart_store::Store::open_existing(&self._dir.path().join("sandchart.db")).unwrap();
        store.upsert_candles(&id(), TF, candles).unwrap();
    }

    fn follow_loop(&self) -> tokio::task::JoinHandle<()> {
        let app = Arc::clone(&self.app);
        tokio::spawn(async move { app.run_follow().await })
    }

    fn reads(&self) -> u64 {
        self.app.follow.reads.load(Ordering::SeqCst)
    }

    /// The agent starts at bar `FIRST` and publishes.
    async fn begin(&self) -> ReplayState {
        let st = self
            .agent
            .replay_start(&id(), TF, T0 + FIRST * H)
            .await
            .unwrap();
        self.publish().await;
        st
    }

    async fn publish(&self) {
        self.agent.agent_publish("a", false, false).await.unwrap();
    }

    async fn step(&self, n: u32) {
        self.agent.replay_step(n).await.unwrap();
        self.publish().await;
    }

    async fn open_trade(&self) {
        let cut = self.agent_state().cut;
        self.agent
            .replay_command(Command::Open {
                time: cut,
                side: Side::Long,
                stop: 9_000,
                take: 99_000,
            })
            .unwrap();
        self.publish().await;
    }

    fn agent_state(&self) -> ReplayState {
        self.agent.replay_state(TF, 0, 0).unwrap()
    }

    fn app_state(&self) -> ReplayState {
        self.app.replay_state(TF, 0, 0).unwrap()
    }

    /// Both engines show the same session, at the base and at a higher timeframe.
    fn assert_same(&self) {
        assert_eq!(self.app_state(), self.agent_state());
        assert_eq!(
            self.app.replay_state(Timeframe::H4, 0, 0).unwrap(),
            self.agent.replay_state(Timeframe::H4, 0, 0).unwrap()
        );
    }
}

fn setup() -> Setup {
    setup_with(Arc::new(Offline::default()))
}

/// [`setup`] with the agent's engine on `agent_provider`.
fn setup_with(agent_provider: Arc<dyn Provider>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    // Bar 99 has closed, bar 100 has not: the agent catches up at bar 99.
    let now = Arc::new(AtomicI64::new(cut_after(BARS - 1) + H / 2));
    let clock = {
        let now = Arc::clone(&now);
        Arc::new(move || now.load(Ordering::SeqCst))
    };
    let app_provider = Arc::new(Offline::default());
    let app = Engine::open_with_clock(
        dir.path(),
        None,
        vec![app_provider.clone() as Arc<dyn Provider>],
        clock.clone(),
    )
    .unwrap();
    {
        let mut store = lock(&app.shared.store);
        store
            .upsert_instruments(&[Instrument {
                id: id(),
                base: "BTC".into(),
                quote: "USDT".into(),
                price_scale: 2,
                qty_scale: 5,
            }])
            .unwrap();
        store.upsert_candles(&id(), TF, &bars(0, BARS)).unwrap();
    }
    let agent =
        Engine::open_secondary_with_clock(dir.path(), None, vec![agent_provider], clock).unwrap();
    Setup {
        app: Arc::new(app),
        agent,
        app_provider,
        now,
        _dir: dir,
    }
}

/// Long enough for one check to see a write made before it.
fn one_check() -> Duration {
    FOLLOW_CHECK + Duration::from_millis(50)
}

/// The events received since the last drain; those a full buffer dropped are skipped.
fn drain(rx: &mut broadcast::Receiver<FollowEvent>) -> Vec<FollowEvent> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(e) => out.push(e),
            Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return out,
        }
    }
}

fn count(events: &[FollowEvent], e: &FollowEvent) -> usize {
    events.iter().filter(|x| *x == e).count()
}

fn refused<T: std::fmt::Debug>(r: Result<T, EngineError>, msg: &str) {
    match r {
        Err(EngineError::Replay(m)) => assert_eq!(m, msg),
        other => panic!("expected {msg:?}, got {other:?}"),
    }
}

#[tokio::test]
async fn follow_shows_the_same_state_as_the_writer() {
    let t = setup();
    t.begin().await;
    t.step(3).await;
    t.open_trade().await;
    t.step(2).await;
    let st = t.app.replay_follow("a").await.unwrap();
    assert_eq!(st, t.agent_state());
    assert_eq!(st.cut, cut_after(FIRST + 5));
    assert_eq!(st.trades.len(), 1);
    t.assert_same();
}

#[tokio::test(start_paused = true)]
async fn follow_sees_a_step_and_a_trade_within_one_check() {
    let t = setup();
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    sleep(one_check()).await;
    assert!(drain(&mut rx).is_empty(), "nothing changed yet");

    t.step(2).await;
    t.open_trade().await;
    sleep(one_check()).await;
    t.assert_same();
    let st = t.app_state();
    assert_eq!(st.cut, cut_after(FIRST + 2));
    assert_eq!(st.trades[0].reason, ExitReason::Open);
    assert!(drain(&mut rx).contains(&FollowEvent::Changed));
}

#[tokio::test]
async fn follow_refuses_steps_and_commands() {
    let t = setup();
    t.begin().await;
    let before = t.app.replay_follow("a").await.unwrap();
    refused(t.app.replay_step(1).await, REFUSED);
    refused(t.app.replay_step_until(None, 1).await, REFUSED);
    refused(
        t.app.replay_command(Command::Open {
            time: before.cut,
            side: Side::Long,
            stop: 9_000,
            take: 99_000,
        }),
        REFUSED,
    );
    refused(t.app.replay_set_base(Timeframe::H4).await, REFUSED);
    assert_eq!(t.app_state(), before);
}

#[tokio::test(start_paused = true)]
async fn hash_mismatch_fails_and_keeps_the_last_state() {
    let t = setup();
    t.begin().await;
    // The agent loaded bar 55 before it was changed; the app loads the changed one.
    t.store(&[Candle {
        close: bar(55).close + 1,
        ..bar(55)
    }]);
    let good = t.app.replay_follow("a").await.unwrap();
    let good_export = t.app.replay_export().unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();

    t.step(10).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Failed(FAILED.into())]);
    // All of it, `at_end` too: dropping the unchecked candles does not end the session.
    assert_eq!(t.app_state(), good);
    assert!(!t.app_state().at_end);
    assert_eq!(t.app.replay_export().unwrap(), good_export);

    // It keeps polling: the next row fails again, and the state stays.
    t.step(1).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Failed(FAILED.into())]);
    assert_eq!(t.app_state(), good);
}

#[tokio::test(start_paused = true)]
async fn follow_extends_from_the_cache_when_the_agent_steps_past_loaded_candles() {
    let t = setup();
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    let _run = t.follow_loop();
    // Newer bars reach the cache after the app loaded the session; the agent reads them.
    t.store(&bars(BARS, BARS + 40));
    t.now.store(cut_after(BARS + 39) + H / 2, Ordering::SeqCst);
    t.step(49).await;
    sleep(one_check()).await;
    t.assert_same();
    t.step(20).await;
    t.open_trade().await;
    sleep(one_check()).await;
    t.assert_same();
    assert_eq!(t.app_state().cut, cut_after(FIRST + 69));
    assert_eq!(t.app_provider.calls.load(Ordering::SeqCst), 0);
}

/// The newest cached open time of the pair, read as another process would.
fn newest_cached(t: &Setup) -> Option<i64> {
    sandchart_store::Store::open_existing(&t._dir.path().join("sandchart.db"))
        .unwrap()
        .newest_open_time(&id(), TF)
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn bars_the_writer_loads_after_the_cache_are_stored_for_the_follower() {
    // Bars 100 to 139 closed after the cache was filled: only the exchange has them.
    let t = setup_with(Arc::new(Serves {
        bars: bars(0, BARS + 40),
    }));
    t.now.store(cut_after(BARS + 39) + H / 2, Ordering::SeqCst);
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    let _run = t.follow_loop();
    // A step reveals the loaded bars, then loads the newer ones for the next step.
    t.step(49).await;
    t.step(20).await;
    assert_eq!(t.agent_state().cut, cut_after(FIRST + 69));
    assert_eq!(newest_cached(&t), Some(bar(BARS + 39).open_time));
    sleep(one_check()).await;
    t.assert_same();
    assert_eq!(t.app_state().cut, cut_after(FIRST + 69));
    assert_eq!(t.app_provider.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn newer_bars_after_a_gap_are_not_stored() {
    // The exchange lacks bar 100: the window it sends does not follow the cache.
    let mut served = bars(0, BARS);
    served.extend(bars(BARS + 1, BARS + 40));
    let t = setup_with(Arc::new(Serves { bars: served }));
    t.now.store(cut_after(BARS + 39) + H / 2, Ordering::SeqCst);
    t.begin().await;
    t.step(49).await;
    t.step(10).await;
    assert!(
        t.agent_state().cut > cut_after(BARS),
        "the session read the window"
    );
    assert_eq!(newest_cached(&t), Some(bar(BARS - 1).open_time));
}

#[tokio::test(start_paused = true)]
async fn failed_then_matching_row_recovers() {
    let t = setup();
    t.begin().await;
    // The agent loaded bar 55 before it was changed; the app loads the changed one.
    t.store(&[Candle {
        high: bar(55).high + 5,
        ..bar(55)
    }]);
    let good = t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(10).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Failed(FAILED.into())]);
    assert_eq!(t.app_state(), good);

    // The cache holds the agent's bar again: the next row matches.
    t.store(&[bar(55)]);
    t.step(1).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    t.assert_same();
    assert_eq!(t.app_state().cut, cut_after(FIRST + 11));
    assert_eq!(t.app_provider.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn ended_session_sends_ended() {
    let t = setup();
    t.begin().await;
    t.step(2).await;
    t.app.replay_follow("a").await.unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.agent.agent_end("a").await.unwrap();
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Ended]);
    // Once only; the session stays shown, at its end: the agent's will not go on.
    sleep(FOLLOW_STALE * 2).await;
    assert!(drain(&mut rx).is_empty());
    let st = t.app_state();
    assert!(st.at_end);
    assert_eq!(
        ReplayState {
            at_end: false,
            ..st
        },
        t.agent_state()
    );
}

#[tokio::test(start_paused = true)]
async fn ended_is_sent_after_a_failed_row() {
    let t = setup();
    t.begin().await;
    t.store(&[Candle {
        close: bar(55).close + 1,
        ..bar(55)
    }]);
    t.app.replay_follow("a").await.unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(10).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Failed(FAILED.into())]);
    t.agent.agent_end("a").await.unwrap();
    sleep(one_check()).await;
    assert_eq!(
        drain(&mut rx),
        vec![FollowEvent::Failed(FAILED.into()), FollowEvent::Ended]
    );
    sleep(FOLLOW_STALE * 2).await;
    assert!(drain(&mut rx).is_empty(), "no Stale for an ended session");
}

#[tokio::test(start_paused = true)]
async fn unfollow_after_a_failed_row_reads_the_dropped_candles_again() {
    let t = setup();
    t.begin().await;
    t.store(&[Candle {
        close: bar(55).close + 1,
        ..bar(55)
    }]);
    let good = t.app.replay_follow("a").await.unwrap();
    let _run = t.follow_loop();
    t.step(10).await;
    sleep(one_check()).await;
    assert_eq!(t.app_state(), good);

    t.app.replay_unfollow();
    // As if it had never failed: the cached candles after the cut are there to step to.
    let st = t.app_state();
    assert_eq!(st.cut, cut_after(FIRST));
    assert!(!st.at_end);
    for _ in 0..3 {
        t.app.replay_step(20).await.unwrap();
    }
    let st = t.app_state();
    assert_eq!(st.cut, cut_after(BARS - 1));
    assert!(st.at_end);
}

#[tokio::test(start_paused = true)]
async fn stale_after_60s() {
    let t = setup();
    t.begin().await;
    t.app.replay_follow("a").await.unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    sleep(FOLLOW_STALE - Duration::from_secs(1)).await;
    assert!(drain(&mut rx).is_empty());
    sleep(Duration::from_secs(2)).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Stale]);
    sleep(FOLLOW_STALE * 2).await;
    assert!(drain(&mut rx).is_empty(), "once");

    // A change re-arms it.
    t.step(1).await;
    sleep(one_check()).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Changed]);
    sleep(FOLLOW_STALE).await;
    assert_eq!(drain(&mut rx), vec![FollowEvent::Stale]);
}

#[tokio::test(start_paused = true)]
async fn shown_cut_moves_at_the_follow_speed_and_trades_appear_with_their_bar() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(5)).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    // The agent goes 20 bars ahead and opens a trade at bar 10.
    t.step(10).await;
    t.open_trade().await;
    t.step(10).await;

    // The first bar shows when a check sees the row, then one every 200 ms.
    assert_eq!(rx.recv().await.unwrap(), FollowEvent::Changed);
    let moved = Instant::now();
    assert_eq!(t.app_state().cut, start + H);
    sleep_until(moved + Duration::from_millis(900)).await;
    let st = t.app_state();
    assert_eq!(st.cut, start + 5 * H);
    assert!(st.trades.is_empty());
    sleep_until(moved + Duration::from_millis(1900)).await;
    let st = t.app_state();
    assert_eq!(st.cut, start + 10 * H);
    assert_eq!(st.trades.len(), 1);
    assert_eq!(st.trades[0].reason, ExitReason::Open);
    sleep(Duration::from_secs(3)).await;
    t.assert_same();
    assert_eq!(count(&drain(&mut rx), &FollowEvent::Changed), 19);
}

#[tokio::test(start_paused = true)]
async fn behind_counts_the_base_bars_to_the_agents_cut_while_paced() {
    let t = setup();
    t.begin().await;
    assert_eq!(t.app.replay_follow_behind(), None);
    t.app.replay_follow("a").await.unwrap();
    assert_eq!(t.app.replay_follow_behind(), Some(0));
    t.app.replay_follow_speed(Some(5)).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(6).await;

    // Each move of the shown cut is one bar less behind, down to 0 at the agent's cut.
    let mut seen = Vec::new();
    while seen.last() != Some(&0) {
        assert_eq!(rx.recv().await.unwrap(), FollowEvent::Changed);
        seen.push(t.app.replay_follow_behind().unwrap());
    }
    assert_eq!(seen, [5, 4, 3, 2, 1, 0]);
    t.assert_same();
    t.app.replay_unfollow();
    assert_eq!(t.app.replay_follow_behind(), None);
}

/// A fresh follow shows the agent's cut at once, then plays its next steps at 5 bars a
/// second, without a speed being set.
#[tokio::test(start_paused = true)]
async fn a_fresh_follow_paces_the_next_step_at_5_bars_a_second() {
    let t = setup();
    t.begin().await;
    t.step(7).await;
    let at = t.app.replay_follow("a").await.unwrap().cut;
    assert_eq!(
        at,
        t.agent_state().cut,
        "no replay from the session's start"
    );
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(10).await;
    assert_eq!(rx.recv().await.unwrap(), FollowEvent::Changed);
    let moved = Instant::now();
    assert_eq!(t.app_state().cut, at + H);
    sleep_until(moved + Duration::from_millis(900)).await;
    assert_eq!(t.app_state().cut, at + 5 * H);
    sleep_until(moved + Duration::from_millis(1900)).await;
    assert_eq!(t.app_state().cut, at + 10 * H);
    t.assert_same();
}

/// While the shown cut plays toward the agent's, the bars still move: "no update for a
/// minute" is sent once it has caught up and the agent stayed silent, so no move after it
/// clears the banner.
#[tokio::test(start_paused = true)]
async fn stale_waits_until_the_shown_cut_has_caught_up() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(1)).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    // 89 bars ahead: a minute and a half at 1 bar a second.
    t.store(&bars(BARS, BARS + 40));
    t.now.store(cut_after(BARS + 39) + H / 2, Ordering::SeqCst);
    t.step(49).await;
    t.step(40).await;
    sleep(FOLLOW_STALE + Duration::from_secs(5)).await;
    let events = drain(&mut rx);
    assert!(!events.contains(&FollowEvent::Stale), "still playing");
    assert!(t.app_state().cut < start + 89 * H);
    sleep(Duration::from_secs(30)).await;
    assert_eq!(t.app_state().cut, start + 89 * H);
    let events = drain(&mut rx);
    assert_eq!(events.last(), Some(&FollowEvent::Stale), "{events:?}");
    sleep(Duration::from_secs(10)).await;
    assert!(drain(&mut rx).is_empty());
}

/// A row that fails while the shown cut is behind shows the last good cut at once, so no
/// paced move comes after the failure and clears its banner.
#[tokio::test(start_paused = true)]
async fn a_failed_row_while_behind_shows_the_last_good_cut_at_once() {
    let t = setup();
    let start = t.begin().await.cut;
    // The app's bar 70 differs from the agent's.
    t.store(&[Candle {
        close: bar(70).close + 1,
        ..bar(70)
    }]);
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(1)).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(10).await;
    sleep(one_check()).await;
    assert!(t.app_state().cut < start + 10 * H, "behind the good cut");
    t.step(15).await;
    sleep(one_check()).await;
    let events = drain(&mut rx);
    assert_eq!(
        events.last(),
        Some(&FollowEvent::Failed(FAILED.into())),
        "{events:?}"
    );
    assert_eq!(t.app_state().cut, start + 10 * H);
    sleep(Duration::from_secs(5)).await;
    assert!(drain(&mut rx).is_empty());
}

#[tokio::test(start_paused = true)]
async fn live_speed_jumps_to_the_agents_cut() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(1)).unwrap();
    let _run = t.follow_loop();
    t.step(10).await;
    sleep(Duration::from_millis(1500)).await;
    let behind = t.app_state().cut;
    assert!(behind > start && behind < start + 10 * H, "{behind}");

    t.app.replay_follow_speed(None).unwrap();
    sleep(Duration::from_millis(10)).await;
    t.assert_same();
}

#[tokio::test]
async fn speed_other_than_1_2_5_10_is_refused() {
    let t = setup();
    for n in [0, 3, 4, 6, 11, 1000] {
        refused(
            t.app.replay_follow_speed(Some(n)),
            &format!("the follow speed is 1, 2, 5 or 10 bars per second, not {n}"),
        );
    }
    for n in [1, 2, 5, 10] {
        t.app.replay_follow_speed(Some(n)).unwrap();
    }
    t.app.replay_follow_speed(None).unwrap();
}

#[tokio::test(start_paused = true)]
async fn unfollow_stops_polling() {
    let t = setup();
    t.begin().await;
    let _run = t.follow_loop();
    t.app.replay_follow("a").await.unwrap();
    sleep(Duration::from_secs(1)).await;
    assert!(t.reads() >= 4, "{}", t.reads());
    t.app.replay_unfollow();
    sleep(Duration::from_millis(10)).await;
    let reads = t.reads();
    sleep(Duration::from_secs(5)).await;
    assert_eq!(t.reads(), reads);
    // The session stays open, at the agent's cut.
    t.assert_same();
}

#[tokio::test(start_paused = true)]
async fn nothing_followed_means_no_polling() {
    let t = setup();
    t.begin().await;
    let _run = t.follow_loop();
    sleep(Duration::from_secs(5)).await;
    assert_eq!(t.reads(), 0);
    // The counter does count: following polls.
    t.app.replay_follow("a").await.unwrap();
    sleep(Duration::from_secs(1)).await;
    assert!(t.reads() >= 4, "{}", t.reads());
}

#[tokio::test(start_paused = true)]
async fn export_of_a_followed_session_equals_the_writers_export() {
    let t = setup();
    t.begin().await;
    t.step(4).await;
    t.open_trade().await;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    assert_eq!(
        t.app.replay_export().unwrap(),
        t.agent.replay_export().unwrap()
    );
    let _run = t.follow_loop();
    t.step(3).await;
    sleep(one_check()).await;
    assert_eq!(
        t.app.replay_export().unwrap(),
        t.agent.replay_export().unwrap()
    );
    assert_eq!(t.app.replay_file_name().unwrap(), "BTCUSDT-1h.replay");
}

#[tokio::test(start_paused = true)]
async fn unfollow_jumps_to_the_agents_cut_and_export_equals_the_writers() {
    let t = setup();
    let start = t.begin().await.cut;
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(Some(1)).unwrap();
    let _run = t.follow_loop();
    t.step(5).await;
    t.open_trade().await;
    t.step(5).await;
    sleep(Duration::from_millis(1500)).await;
    assert!(t.app_state().cut < start + 10 * H, "still behind");

    t.app.replay_unfollow();
    assert_eq!(
        t.app.replay_export().unwrap(),
        t.agent.replay_export().unwrap()
    );
    t.assert_same();
    // A finished, ordinary session: steps and commands as a file's session takes them.
    t.app.replay_step(1).await.unwrap();
    assert_eq!(t.app_state().cut, start + 11 * H);
}

#[tokio::test(start_paused = true)]
async fn run_follow_twice_returns_at_once() {
    let t = setup();
    t.begin().await;
    let _run = t.follow_loop();
    tokio::task::yield_now().await;
    tokio::time::timeout(Duration::from_millis(1), t.app.run_follow())
        .await
        .expect("a second loop returns at once");
    // The first one still follows.
    t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap();
    t.step(2).await;
    sleep(one_check()).await;
    t.assert_same();
}

#[tokio::test(start_paused = true)]
async fn follow_works_when_the_follower_has_more_history_before_the_start() {
    let t = setup();
    // The agent begins with 50 bars of context before the start.
    let begun = t.begin().await;
    assert_eq!(begun.start, 50);
    // Older bars reach the cache later, so the app's session has more context. Context bars
    // may differ between the two; the hash covers the bars from the start on only.
    t.store(&bars(-300, 0));
    t.step(3).await;
    t.open_trade().await;
    t.step(2).await;
    let st = t.app.replay_follow("a").await.unwrap();
    t.app.replay_follow_speed(None).unwrap(); // the steps show at once
    let _run = t.follow_loop();
    t.step(4).await;
    sleep(one_check()).await;
    let (app, agent) = (t.app_state(), t.agent_state());
    assert_eq!(st.start, 350);
    assert_eq!(app.start, 350);
    assert_eq!(agent.start, 50);
    assert_eq!(
        app.bars[app.start as usize..],
        agent.bars[agent.start as usize..]
    );
    assert_eq!((app.cut, app.at_end), (agent.cut, agent.at_end));
    assert_eq!(app.trades, agent.trades);
    assert_eq!(app.stats, agent.stats);
    assert_eq!(app.cut, cut_after(FIRST + 9));
}

#[tokio::test]
async fn follow_of_an_unknown_id_is_refused() {
    let t = setup();
    t.begin().await;
    refused(t.app.replay_follow("nope").await, "no agent session nope");
    refused(t.app.replay_state(TF, 0, 0), "no replay is open");
}

#[tokio::test]
async fn follow_of_a_row_whose_candles_differ_is_refused() {
    let t = setup();
    t.begin().await;
    t.step(10).await;
    t.store(&[Candle {
        low: bar(55).low - 1,
        ..bar(55)
    }]);
    refused(t.app.replay_follow("a").await, FAILED);
    refused(t.app.replay_state(TF, 0, 0), "no replay is open");
}
