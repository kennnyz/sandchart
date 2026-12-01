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
const REVIEWING: &str = "this replay is being reviewed; leave the review to use it yourself";
const AGENTS: &str = "this replay is an agent's session; start a replay of your own to trade";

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

    /// The agent starts at bar `FIRST` at the legacy account, as the MCP server does, and
    /// publishes.
    async fn begin(&self) -> ReplayState {
        self.agent
            .replay_start(&id(), TF, T0 + FIRST * H)
            .await
            .unwrap();
        self.agent
            .replay_set_account(sandchart_core::replay::legacy_account(2))
            .unwrap();
        let st = self.agent_state();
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

    /// After Disconnect the app reviews the agent's session as it stood: the same state,
    /// at its end (a review goes no further).
    fn assert_reviewed(&self) {
        for tf in [TF, Timeframe::H4] {
            let app = self.app.replay_state(tf, 0, 0).unwrap();
            assert!(app.at_end);
            let agent = self.agent.replay_state(tf, 0, 0).unwrap();
            assert_eq!(
                app,
                ReplayState {
                    at_end: true,
                    ..agent
                }
            );
        }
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
async fn unfollow_after_a_failed_row_reviews_the_last_good_state() {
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

    // A review of the last good row: never the candles after it, never a step.
    t.app.replay_unfollow();
    let st = t.app_state();
    assert_eq!(
        st,
        ReplayState {
            at_end: true,
            ..good
        }
    );
    assert!(t.app.replay_follow_status().unwrap().reviewing);
    refused(t.app.replay_step(1).await, REVIEWING);
    t.app.replay_unfollow();
    refused(t.app.replay_step(1).await, AGENTS);
    let st = t.app_state();
    assert_eq!(st.cut, cut_after(FIRST));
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
    // The agent goes 20 bars ahead and opens a trade at bar 10.
    t.step(10).await;
    t.open_trade().await;
    t.step(10).await;
    // The loop starts once the agent is done, so it reads one row: one `Changed` per bar.
    let _run = t.follow_loop();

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

/// The base bars the shown cut is behind its target, `None` when nothing is watched.
fn behind(app: &Engine) -> Option<u32> {
    app.replay_follow_status().map(|st| st.behind)
}

#[tokio::test(start_paused = true)]
async fn behind_counts_the_base_bars_to_the_agents_cut_while_paced() {
    let t = setup();
    t.begin().await;
    assert_eq!(behind(&t.app), None);
    t.app.replay_follow("a").await.unwrap();
    assert_eq!(behind(&t.app), Some(0));
    t.app.replay_follow_speed(Some(5)).unwrap();
    let mut rx = t.app.follow_events();
    let _run = t.follow_loop();
    t.step(6).await;

    // Each move of the shown cut is one bar less behind, down to 0 at the agent's cut.
    let mut seen = Vec::new();
    while seen.last() != Some(&0) {
        assert_eq!(rx.recv().await.unwrap(), FollowEvent::Changed);
        seen.push(behind(&t.app).unwrap());
    }
    assert_eq!(seen, [5, 4, 3, 2, 1, 0]);
    t.assert_same();
    // Disconnected, it is a review at the agent's cut.
    t.app.replay_unfollow();
    assert_eq!(behind(&t.app), Some(0));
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
    // The session stays open, at the agent's cut, in review.
    t.assert_reviewed();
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
    t.assert_reviewed();
    assert_eq!(t.app_state().cut, start + 10 * H);
    // A review of the agent's session, never one the owner steps or trades in.
    refused(t.app.replay_step(1).await, REVIEWING);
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

mod marks {
    use sandchart_core::marks::{Mark, MarkBody, MarksView, Shape, ViewDrawing, ViewNote};

    use super::super::FOLLOW_NOTE_DWELL;
    use super::*;

    const MARKS_FAILED: &str = "cannot show the agent's session: its marks do not fit its candles";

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
            params: vec![(
                "period".into(),
                sandchart_core::marks::ParamValue::Int(period),
            )],
        }
    }

    /// Waits in paused time until `done` holds, looking every 10 ms; fails after a minute.
    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(Instant::now() < end, "timed out waiting until {what}");
            sleep(Duration::from_millis(10)).await;
        }
    }

    /// The next follow event, failing after a minute without one.
    async fn next(rx: &mut broadcast::Receiver<FollowEvent>) -> FollowEvent {
        tokio::time::timeout(Duration::from_secs(60), rx.recv())
            .await
            .expect("a follow event within a minute")
            .unwrap()
    }

    impl Setup {
        /// Waits until the follower shows the agent's state, then checks it at 4h too.
        async fn settle(&self) {
            until("the follower shows the agent's state", || {
                self.app_state() == self.agent_state()
            })
            .await;
            self.assert_same();
        }

        /// The follower's state at every `Changed` from now on, with the time it came, until
        /// the shown cut is the agent's. Any other event fails.
        async fn play(
            &self,
            rx: &mut broadcast::Receiver<FollowEvent>,
        ) -> Vec<(Instant, ReplayState)> {
            let target = self.agent_state().cut;
            let mut out: Vec<(Instant, ReplayState)> = Vec::new();
            while out.last().is_none_or(|(_, st)| st.cut != target) {
                assert_eq!(next(rx).await, FollowEvent::Changed);
                out.push((Instant::now(), self.app_state()));
            }
            out
        }
    }

    /// The bars (from `start`) of the shown cuts that `play` saw, each once, in order.
    fn shown_bars(played: &[(Instant, ReplayState)], start: i64) -> Vec<i64> {
        let mut bars: Vec<i64> = played.iter().map(|(_, st)| (st.cut - start) / H).collect();
        bars.dedup();
        bars
    }

    /// How long the follower stayed on bar `bar` (from `start`): from the first state at it
    /// to the first state after it.
    fn stay(played: &[(Instant, ReplayState)], start: i64, bar: i64) -> Duration {
        let at = |b: i64| {
            played
                .iter()
                .find(|(_, st)| st.cut == start + b * H)
                .map(|(t, _)| *t)
                .unwrap_or_else(|| panic!("bar {b} was not shown"))
        };
        at(bar + 1) - at(bar)
    }

    fn mark_calls(e: &Engine) -> u64 {
        e.indicators.mark_calls.load(Ordering::SeqCst)
    }

    impl Setup {
        /// The agent marks `body` at its cut and publishes.
        async fn mark(&self, body: MarkBody) {
            self.agent.replay_mark(body).await.unwrap();
            self.publish().await;
        }

        fn app_marks(&self) -> MarksView {
            self.app_state().marks
        }
    }

    fn drawing(p: i64, since: i64) -> ViewDrawing {
        ViewDrawing {
            id: "d1".into(),
            shape: Shape::Level { p },
            label: None,
            since,
        }
    }

    fn view(drawings: Vec<ViewDrawing>, notes: Vec<ViewNote>) -> MarksView {
        MarksView {
            drawings,
            notes,
            indicators: vec![],
        }
    }

    #[tokio::test]
    async fn mark_refused_while_following() {
        let t = setup();
        t.begin().await;
        t.app.replay_follow("a").await.unwrap();
        refused(t.app.replay_mark(note("mine")).await, REFUSED);
        refused(t.app.replay_mark(level(10_000)).await, REFUSED);
        assert_eq!(t.app_marks(), MarksView::default());
    }

    #[tokio::test(start_paused = true)]
    async fn follower_shows_only_marks_up_to_its_shown_cut() {
        let t = setup();
        let start = t.begin().await.cut;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(5)).unwrap();
        let mut rx = t.app.follow_events();
        // The agent goes 20 bars ahead: a level at bar 5, erased at bar 12, a note at bar 15.
        t.step(5).await;
        t.mark(level(10_000)).await;
        t.step(7).await;
        t.mark(MarkBody::Erase { id: "d1".into() }).await;
        t.step(3).await;
        t.mark(note("pullback held")).await;
        t.step(5).await;

        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        let played = t.play(&mut rx).await;
        assert_eq!(shown_bars(&played, start), (1..=20).collect::<Vec<_>>());
        let noted = vec![ViewNote {
            time: start + 15 * H,
            text: "pullback held".into(),
        }];
        // The whole view at every shown cut.
        for (_, st) in &played {
            let want = match (st.cut - start) / H {
                0..5 => view(vec![], vec![]),
                5..12 => view(vec![drawing(10_000, start + 5 * H)], vec![]),
                12..15 => view(vec![], vec![]),
                _ => view(vec![], noted.clone()),
            };
            assert_eq!(st.marks, want, "at {}", st.cut);
        }
        // A bar every 200 ms, and 2 s on the note's bar.
        assert_eq!(stay(&played, start, 15), FOLLOW_NOTE_DWELL);
        for bar in (1..20).filter(|&b| b != 15) {
            assert_eq!(
                stay(&played, start, bar),
                Duration::from_millis(200),
                "bar {bar}"
            );
        }
        t.assert_same();
    }

    #[tokio::test(start_paused = true)]
    async fn paced_follow_holds_two_seconds_on_a_note() {
        assert_eq!(FOLLOW_NOTE_DWELL, Duration::from_secs(2));
        let t = setup();
        let start = t.begin().await.cut;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(5)).unwrap();
        let mut rx = t.app.follow_events();
        // Two notes on bar 3 hold once.
        t.step(3).await;
        t.mark(note("one")).await;
        t.mark(note("two")).await;
        t.step(3).await;
        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        let played = t.play(&mut rx).await;
        assert_eq!(shown_bars(&played, start), [1, 2, 3, 4, 5, 6]);
        assert_eq!(played.len(), 6, "one Changed a bar");
        assert_eq!(played[2].1.marks.notes.len(), 2);
        assert_eq!(stay(&played, start, 3), FOLLOW_NOTE_DWELL, "held once");
        for bar in [1, 2, 4, 5] {
            assert_eq!(
                stay(&played, start, bar),
                Duration::from_millis(200),
                "bar {bar}"
            );
        }
        t.assert_same();
    }

    #[tokio::test(start_paused = true)]
    async fn live_follow_does_not_hold() {
        let t = setup();
        t.begin().await;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(None).unwrap();
        let _run = t.follow_loop();
        t.step(3).await;
        t.mark(note("seen at once")).await;
        t.step(3).await;
        let wrote = Instant::now();
        t.settle().await;
        assert!(wrote.elapsed() <= one_check(), "{:?}", wrote.elapsed());
        // Nor does a later step onto another note's bar.
        t.mark(note("again")).await;
        t.step(2).await;
        let wrote = Instant::now();
        t.settle().await;
        assert!(wrote.elapsed() <= one_check(), "{:?}", wrote.elapsed());
        assert_eq!(t.app_marks().notes.len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_hold_ends_when_the_speed_changes() {
        let t = setup();
        let start = t.begin().await.cut;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(5)).unwrap();
        let mut rx = t.app.follow_events();
        t.step(1).await;
        t.mark(note("first")).await;
        t.step(2).await;
        t.mark(note("second")).await;
        t.step(3).await;
        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        let held = Instant::now();
        assert_eq!(t.app_state().cut, start + H);
        // No move is due before the hold ends, so halfway through it is still there.
        sleep_until(held + FOLLOW_NOTE_DWELL / 2).await;
        assert_eq!(t.app_state().cut, start + H, "held on the first note");
        // A new speed ends the hold: its first move comes at once.
        t.app.replay_follow_speed(Some(10)).unwrap();
        let changed = Instant::now();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        assert_eq!(t.app_state().cut, start + 2 * H);
        assert_eq!(Instant::now(), changed, "at once");
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        assert_eq!(t.app_state().cut, start + 3 * H);
        let held = Instant::now();
        assert_eq!(
            held - changed,
            Duration::from_millis(100),
            "a beat of speed 10"
        );
        sleep_until(held + FOLLOW_NOTE_DWELL / 2).await;
        assert_eq!(t.app_state().cut, start + 3 * H, "held on the second note");
        // Live ends it too, at the agent's cut, at once.
        t.app.replay_follow_speed(None).unwrap();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        assert!(held.elapsed() < FOLLOW_NOTE_DWELL);
        t.assert_same();
    }

    #[tokio::test(start_paused = true)]
    async fn ended_is_not_delayed_by_a_note_hold() {
        let t = setup();
        let start = t.begin().await.cut;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(5)).unwrap();
        let mut rx = t.app.follow_events();
        t.step(1).await;
        t.mark(note("held here")).await;
        t.step(4).await;
        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        let held = Instant::now();
        sleep_until(held + Duration::from_millis(500)).await;
        t.agent.agent_end("a").await.unwrap();
        assert_eq!(next(&mut rx).await, FollowEvent::Ended);
        assert!(held.elapsed() < FOLLOW_NOTE_DWELL, "{:?}", held.elapsed());
        assert_eq!(t.app_state().cut, start + H, "still held");
        // The polling goes on through the hold.
        let reads = t.reads();
        until("the follow loop reads again", || t.reads() > reads).await;
        assert!(held.elapsed() < FOLLOW_NOTE_DWELL, "{:?}", held.elapsed());
    }

    #[tokio::test(start_paused = true)]
    async fn unfollow_shows_all_marks() {
        let t = setup();
        let start = t.begin().await.cut;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(1)).unwrap();
        let mut rx = t.app.follow_events();
        t.step(2).await;
        t.mark(level(10_000)).await;
        t.step(6).await;
        t.mark(note("late note")).await;
        t.step(2).await;
        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        assert_eq!(t.app_state().cut, start + H, "behind");
        assert!(t.app_marks().drawings.is_empty());

        t.app.replay_unfollow();
        assert_eq!(t.app_state().cut, start + 10 * H);
        assert_eq!(
            t.app_marks(),
            view(
                vec![drawing(10_000, start + 2 * H)],
                vec![ViewNote {
                    time: start + 8 * H,
                    text: "late note".into(),
                }]
            )
        );
        t.assert_reviewed();
        assert_eq!(
            t.app.replay_export().unwrap(),
            t.agent.replay_export().unwrap()
        );
    }

    #[tokio::test(start_paused = true)]
    async fn follow_right_after_start_shows_only_marks_up_to_the_agents_cut() {
        let t = setup();
        let start = t.begin().await.cut;
        t.mark(level(10_000)).await;
        let st = t.app.replay_follow("a").await.unwrap();
        assert_eq!(st.cut, start);
        assert_eq!(st.marks, view(vec![drawing(10_000, start)], vec![]));
        t.assert_same();
        t.app.replay_follow_speed(None).unwrap();
        let _run = t.follow_loop();
        // What the agent marks later comes with the row of that cut.
        t.step(2).await;
        t.settle().await;
        assert_eq!(t.app_marks(), view(vec![drawing(10_000, start)], vec![]));
        t.mark(note("two bars in")).await;
        t.settle().await;
        assert_eq!(t.app_marks().notes.len(), 1);
    }

    fn row_marks(t: &Setup) -> Vec<Mark> {
        sandchart_store::Store::open_existing(&t._dir.path().join("sandchart.db"))
            .unwrap()
            .agent_session("a")
            .unwrap()
            .unwrap()
            .marks
    }

    /// Rewrites the agent's row with `marks`, as a broken writer would. The clock moves on,
    /// so the agent's next row is stamped after it.
    fn put_marks(t: &Setup, marks: Vec<Mark>) {
        let mut store =
            sandchart_store::Store::open_existing(&t._dir.path().join("sandchart.db")).unwrap();
        let mut row = store.agent_session("a").unwrap().unwrap();
        row.marks = marks;
        row.updated_at += 1;
        store.put_agent_session(&row).unwrap();
        t.now.fetch_add(1_000, Ordering::SeqCst);
    }

    #[tokio::test(start_paused = true)]
    async fn a_row_whose_marks_do_not_fit_fails_the_follow_and_keeps_the_last_state() {
        let t = setup();
        let start = t.begin().await.cut;
        t.mark(level(10_000)).await;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(None).unwrap();
        let mut rx = t.app.follow_events();
        let _run = t.follow_loop();
        t.step(3).await;
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        let good = t.app_state();
        assert_eq!(good.cut, start + 3 * H);

        // The next row's candles match, but it erases a drawing that never was. Nothing
        // awaits a timer between the two writes, so no check reads the first one alone.
        t.agent.replay_step(2).await.unwrap();
        t.publish().await;
        let mut marks = row_marks(&t);
        marks.push(Mark {
            time: start + 5 * H,
            body: MarkBody::Erase { id: "d9".into() },
        });
        put_marks(&t, marks);
        assert_eq!(
            next(&mut rx).await,
            FollowEvent::Failed(MARKS_FAILED.into())
        );
        assert_eq!(t.app_state(), good);

        // A following row that fits is shown again.
        t.step(1).await;
        assert_eq!(next(&mut rx).await, FollowEvent::Changed);
        t.settle().await;
        assert!(drain(&mut rx).is_empty());

        // A follow that starts on such a row is refused.
        let marks = t.agent_state().marks;
        assert_eq!(marks.drawings.len(), 1);
        put_marks(
            &t,
            vec![Mark {
                time: start,
                body: MarkBody::Erase { id: "d9".into() },
            }],
        );
        t.app.replay_unfollow();
        refused(t.app.replay_follow("a").await, MARKS_FAILED);
    }

    #[tokio::test]
    async fn a_mark_for_a_session_replaced_meanwhile_is_refused() {
        let t = setup();
        t.begin().await;
        // The mark stops after its module check; meanwhile a new session replaces this one.
        let gate = t.agent.mark_gate.write().await;
        let (marked, ()) = tokio::join!(t.agent.replay_mark(sma(3)), async {
            t.agent.replay_start(&id(), TF, T0 + 60 * H).await.unwrap();
            drop(gate);
        });
        refused(
            marked,
            "the replay changed while the mark was checked; mark it again",
        );
        assert_eq!(t.agent_state().marks, MarksView::default());
        assert_eq!(
            t.agent.replay_mark(sma(3)).await.unwrap(),
            Some("i1".into())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_row_with_unchanged_marks_skips_the_check() {
        let t = setup();
        t.begin().await;
        t.mark(level(10_000)).await;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(None).unwrap();
        let _run = t.follow_loop();
        let checks = || t.app.follow.marks_checks.load(Ordering::SeqCst);
        t.step(2).await;
        t.settle().await;
        assert_eq!(checks(), 0, "the same marks over more confirmed candles");
        t.mark(note("new")).await;
        t.settle().await;
        assert_eq!(checks(), 1);
        t.step(1).await;
        t.settle().await;
        assert_eq!(checks(), 1);
    }

    fn memo_held(e: &Engine) -> bool {
        e.indicators.mark_memo_held()
    }

    /// The results of the last session do not outlive it: an exit or a new session clears
    /// them.
    #[tokio::test]
    async fn mark_indicator_results_go_with_their_session() {
        let t = setup();
        t.begin().await;
        t.agent.replay_mark(sma(3)).await.unwrap();
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert!(memo_held(&t.agent));
        t.agent.replay_exit();
        assert!(!memo_held(&t.agent), "cleared by the exit");
        t.begin().await;
        t.agent.replay_mark(sma(3)).await.unwrap();
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert!(memo_held(&t.agent));
        t.begin().await;
        assert!(!memo_held(&t.agent), "cleared when a session replaces it");
    }

    #[tokio::test]
    async fn mark_indicators_are_computed_once_per_change_of_the_session() {
        let t = setup();
        t.begin().await;
        t.agent.replay_mark(sma(3)).await.unwrap();
        let a = t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        let b = t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert_eq!(format!("{a:?}"), format!("{b:?}"));
        assert_eq!(mark_calls(&t.agent), 1);
        // Other bars asked for, a step, a mark: computed again.
        t.agent
            .replay_mark_indicators(Timeframe::H4, 0)
            .await
            .unwrap();
        assert_eq!(mark_calls(&t.agent), 2);
        t.agent.replay_step(1).await.unwrap();
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert_eq!(mark_calls(&t.agent), 3);
        t.agent.replay_mark(sma(5)).await.unwrap();
        let both = t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert_eq!(both.len(), 2);
        assert_eq!(mark_calls(&t.agent), 5);
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert_eq!(mark_calls(&t.agent), 5);
        // A new session starts afresh, though at the same version.
        t.begin().await;
        t.agent.replay_mark(sma(3)).await.unwrap();
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        assert_eq!(mark_calls(&t.agent), 6);
    }

    #[tokio::test]
    async fn mark_indicators_after_catch_up_read_the_session_not_the_cache() {
        let t = setup();
        t.begin().await;
        t.agent.replay_mark(sma(3)).await.unwrap();
        // Bar 99 is the last closed one: the session catches up there.
        t.agent.replay_step(60).await.unwrap();
        let st = t.agent_state();
        assert!(st.caught_up);
        assert_eq!(st.cut, cut_after(BARS - 1));
        let from = bar(90).open_time;
        let before = t.agent.replay_mark_indicators(TF, from).await.unwrap();
        let computed = before[0].result.as_ref().unwrap();
        assert_eq!(computed.last_time, bar(BARS - 1).open_time);
        // The cache gets bars after the cut, which a chart of the pair would show.
        t.store(&bars(BARS, BARS + 3));
        t.now.store(cut_after(BARS + 2) + H / 2, Ordering::SeqCst);
        // Another cut-off first, so the next call computes afresh instead of from the memo.
        t.agent.replay_mark_indicators(TF, 0).await.unwrap();
        let calls = mark_calls(&t.agent);
        let after = t.agent.replay_mark_indicators(TF, from).await.unwrap();
        assert_eq!(mark_calls(&t.agent), calls + 1, "computed again");
        assert_eq!(format!("{before:?}"), format!("{after:?}"));
        assert_eq!(
            t.agent
                .replay_mark_indicators(Timeframe::H4, 0)
                .await
                .unwrap()[0]
                .result
                .as_ref()
                .unwrap()
                .last_time,
            Timeframe::H4.bucket_start(bar(BARS - 1).open_time)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_follower_behind_an_indicator_on_gets_none_until_it_reaches_it() {
        let t = setup();
        let start = t.begin().await.cut;
        // The modules load on a plain thread: waiting for them lets paused time jump, so
        // both engines are ready before anything is timed.
        t.agent.indicators().await;
        t.app.indicators().await;
        t.app.replay_follow("a").await.unwrap();
        t.app.replay_follow_speed(Some(5)).unwrap();
        let mut rx = t.app.follow_events();
        t.step(3).await;
        t.mark(sma(3)).await;
        t.step(3).await;
        // The loop starts once the agent is done, so its first check reads the last row.
        let _run = t.follow_loop();
        // At every shown cut: nothing before bar 3, the agent's i1 from it on.
        let mut seen = Vec::new();
        while seen.last() != Some(&6) {
            assert_eq!(next(&mut rx).await, FollowEvent::Changed);
            let bar = (t.app_state().cut - start) / H;
            let shown = t.app.replay_mark_indicators(TF, 0).await.unwrap();
            assert_eq!((t.app_state().cut - start) / H, bar, "read at one cut");
            let ids: Vec<&str> = shown.iter().map(|r| r.instance.as_str()).collect();
            assert_eq!(ids, if bar < 3 { vec![] } else { vec!["i1"] }, "bar {bar}");
            seen.push(bar);
        }
        assert_eq!(seen, [1, 2, 3, 4, 5, 6]);
        t.assert_same();
        assert_eq!(
            format!("{:?}", t.app.replay_mark_indicators(TF, 0).await.unwrap()),
            format!("{:?}", t.agent.replay_mark_indicators(TF, 0).await.unwrap())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn marks_version_changes_only_with_the_marks() {
        let t = setup();
        let start = t.begin().await.cut;
        let v0 = t.agent_state().marks_version;
        assert_eq!(
            v0,
            t.app
                .replay_open(&t.agent.replay_export().unwrap())
                .unwrap()
                .marks_version
        );
        t.app.replay_exit();
        t.step(2).await;
        assert_eq!(t.agent_state().marks_version, v0, "a step leaves the marks");
        t.mark(level(10_000)).await;
        let v1 = t.agent_state().marks_version;
        assert_ne!(v1, v0);
        t.step(1).await;
        assert_eq!(t.agent_state().marks_version, v1);
        assert_eq!(
            t.agent
                .replay_state(Timeframe::H4, 0, 0)
                .unwrap()
                .marks_version,
            v1
        );
        // A follower's changes when its shown cut reaches a mark.
        let st = t.app.replay_follow("a").await.unwrap();
        assert_eq!(st.marks_version, v1, "the same marks in another session");
        t.app.replay_follow_speed(Some(1)).unwrap();
        t.step(2).await;
        t.mark(note("later")).await;
        let _run = t.follow_loop();
        until("one bar on", || t.app_state().cut == start + 4 * H).await;
        assert_eq!(t.app_state().marks_version, v1, "no new mark there");
        until("at the note", || t.app_state().cut == start + 5 * H).await;
        assert_ne!(t.app_state().marks_version, v1);
        assert_eq!(t.app_state().marks_version, t.agent_state().marks_version);
    }

    /// The budget is 50 ms in a release build; a debug build gets ten times that.
    #[tokio::test]
    async fn publishing_2000_marks_stays_under_50_ms() {
        let t = setup();
        t.begin().await;
        t.step(10).await;
        for i in 0..2_000 {
            let body = if i % 100 == 0 {
                level(10_000 + i)
            } else {
                note(&format!("note {i} with some words in it"))
            };
            t.agent.replay_mark(body).await.unwrap();
        }
        assert_eq!(t.agent_state().marks.notes.len(), 1_980);
        let at = std::time::Instant::now();
        t.publish().await;
        let took = at.elapsed();
        println!("publishing 2000 marks took {took:?}");
        let budget = if cfg!(debug_assertions) { 500 } else { 50 };
        assert!(took < Duration::from_millis(budget), "{took:?}");
    }
}

mod review;
