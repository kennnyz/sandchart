//! Binance spot market data (public endpoints, no keys).

mod rest;
mod wire;
mod ws;

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use futures::stream::BoxStream;
use sandchart_core::module::{Host, ModuleDef, Role, Scheme, Switch};
use sandchart_core::{Candle, Instrument, Timeframe};
use tokio::time::{self, Instant};
use url::Url;

use crate::net::{Endpoint, HostGate, Net};
use crate::{DayChange, LiveCandle, Provider, ProviderError};

const SOURCE: &str = "binance";
/// Binance serves the same public market data from several hosts (Spot API docs:
/// "General API Information" and "Market Data Only"). REST: the first is the
/// market-data-only host Binance recommends for public data; the others are the main
/// API's base endpoints, `api1`-`api4` last as the docs call them less stable. They are
/// tried in turn when a network cuts or freezes the first (Russian ISPs freeze
/// `binance.vision` after ~16 KB of a response while the main API works). Market streams:
/// the market-data-only host, then the main stream host on both ports the docs list (some
/// networks only let 443 through). The order within a scheme is the order they are tried.
const HOSTS: [Host; 10] = [
    host(Scheme::Https, "data-api.binance.vision", 443, Role::Primary),
    host(Scheme::Https, "api.binance.com", 443, Role::Fallback),
    host(Scheme::Https, "api-gcp.binance.com", 443, Role::Fallback),
    host(Scheme::Https, "api1.binance.com", 443, Role::Fallback),
    host(Scheme::Https, "api2.binance.com", 443, Role::Fallback),
    host(Scheme::Https, "api3.binance.com", 443, Role::Fallback),
    host(Scheme::Https, "api4.binance.com", 443, Role::Fallback),
    host(
        Scheme::Wss,
        "data-stream.binance.vision",
        443,
        Role::Primary,
    ),
    host(Scheme::Wss, "stream.binance.com", 9443, Role::Fallback),
    host(Scheme::Wss, "stream.binance.com", 443, Role::Fallback),
];

const fn host(scheme: Scheme, name: &'static str, port: u16, role: Role) -> Host {
    let purpose = match scheme {
        Scheme::Wss | Scheme::Ws => "live_candles",
        Scheme::Https | Scheme::Http => "market_data",
    };
    Host {
        scheme,
        name,
        port,
        role,
        purpose,
    }
}

/// Binance spot as a module (ADR 0012): on until the user turns it off.
pub const MODULE: ModuleDef = ModuleDef {
    id: "binance",
    rev: 1,
    switch: Switch::DefaultOn,
    hosts: &HOSTS,
    sources: &[SOURCE],
};

/// The base URLs of the module's hosts of one kind, in the order they are tried.
fn base_urls(websocket: bool) -> Vec<Url> {
    HOSTS
        .iter()
        .filter(|h| matches!(h.scheme, Scheme::Wss | Scheme::Ws) == websocket)
        .map(|h| {
            Url::parse(&format!("{}://{}:{}", h.scheme.as_str(), h.name, h.port))
                .expect("static URL")
        })
        .collect()
}

/// No byte for this long means a frozen connection: give up on it and try the next host.
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_INITIAL: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(30);
/// Binance allows 300 connections per 5 minutes per IP ("WebSocket Streams", limits). All
/// live streams of the provider together stay a third under it, on every host taken as one:
/// an attempt that timed out or met a link that froze later may still have arrived.
const CONNECT_BUDGET: usize = 200;
const CONNECT_WINDOW: Duration = Duration::from_secs(300);
/// Places of the budget that background streams (alerts) leave free, so the stream of a
/// chart connects at once when the network is back after they used up their share.
const CONNECT_RESERVE: usize = 20;

pub struct Binance {
    rest: Hosts,
    ws: Hosts,
    net: Net,
    backoff: ws::Backoff,
    idle: Duration,
}

impl Binance {
    pub fn new(rest_base: Url, ws_base: Url) -> Binance {
        Binance::with_hosts(vec![rest_base], vec![ws_base])
    }

    /// Several equivalent hosts, tried in order; the one that last worked is tried first.
    /// The provider may contact exactly these hosts.
    ///
    /// # Panics
    /// If either list is empty.
    pub fn with_hosts(rest: Vec<Url>, ws: Vec<Url>) -> Binance {
        let gate = HostGate::new(rest.iter().chain(&ws).filter_map(Endpoint::of));
        Binance::with_gate(rest, ws, Arc::new(gate))
    }

    /// Like [`Binance::with_hosts`] behind a gate that is shared with others, so the
    /// hosts are contacted only while that gate allows them.
    ///
    /// # Panics
    /// If either list is empty.
    pub fn with_gate(rest: Vec<Url>, ws: Vec<Url>, gate: Arc<HostGate>) -> Binance {
        Binance {
            rest: Hosts::new(rest),
            ws: Hosts::new(ws),
            net: Net::new(gate, STALL_TIMEOUT),
            backoff: ws::Backoff::new(RECONNECT_INITIAL, RECONNECT_MAX),
            idle: ws::IDLE_TIMEOUT,
        }
    }

    /// Override the live-stream reconnect delays (default 1 s up to 30 s).
    pub fn with_reconnect_backoff(mut self, initial: Duration, max: Duration) -> Binance {
        self.backoff = ws::Backoff::new(initial, max);
        self
    }

    /// Override how long a REST response may send nothing before the host counts as
    /// frozen (default 10 s).
    pub fn with_stall_timeout(mut self, stall: Duration) -> Binance {
        self.net = Net::new(Arc::clone(self.net.gate()), stall);
        self
    }

    /// Override how long the live stream may stay silent before it is pinged; as long
    /// again without an answer and it is treated as dropped (default 5 s).
    pub fn with_idle_timeout(mut self, idle: Duration) -> Binance {
        self.idle = idle;
        self
    }

    /// Binance's own hosts, behind a gate that holds exactly them.
    pub fn default_hosts() -> Binance {
        Binance::with_hosts(base_urls(false), base_urls(true))
    }

    /// Binance's own hosts behind a shared gate: they are contacted only while the gate
    /// allows them, which is while the module is on.
    pub fn behind(gate: Arc<HostGate>) -> Binance {
        Binance::with_gate(base_urls(false), base_urls(true), gate)
    }
}

/// Equivalent base URLs and the index of the one to try first, shared by every request
/// and stream of the provider so a working host sticks.
#[derive(Clone)]
pub(super) struct Hosts {
    urls: Arc<[Url]>,
    current: Arc<AtomicUsize>,
    /// When the connection attempts of the last [`CONNECT_WINDOW`] began, oldest first.
    connects: Arc<Mutex<VecDeque<Instant>>>,
}

impl Hosts {
    fn new(urls: Vec<Url>) -> Hosts {
        assert!(!urls.is_empty(), "at least one host");
        Hosts {
            urls: urls.into(),
            current: Arc::new(AtomicUsize::new(0)),
            connects: Arc::default(),
        }
    }

    /// Takes a place in the connection budget, waiting for one when the last
    /// [`CONNECT_WINDOW`] already saw [`CONNECT_BUDGET`] attempts. Whatever the streams do,
    /// no window of that length holds more attempts than the budget; while it is used up
    /// the streams take turns as places come free. A `background` stream stops
    /// [`CONNECT_RESERVE`] places earlier, so a chart's stream waits only once chart streams
    /// alone made that many attempts in the window, and then gets the next free place.
    pub(super) async fn connect_slot(&self, background: bool) {
        let limit = CONNECT_BUDGET - if background { CONNECT_RESERVE } else { 0 };
        loop {
            let free_at = {
                let mut log = self.connects.lock().unwrap_or_else(PoisonError::into_inner);
                let now = Instant::now();
                while log.front().is_some_and(|t| now - *t >= CONNECT_WINDOW) {
                    log.pop_front();
                }
                // Fewer than `limit` attempts remain once this one is a window old.
                match log.len().checked_sub(limit).and_then(|i| log.get(i)) {
                    Some(blocking) => *blocking + CONNECT_WINDOW,
                    None => {
                        log.push_back(now);
                        return;
                    }
                }
            };
            time::sleep_until(free_at).await;
        }
    }

    /// Indexes of all hosts, starting with the current one.
    pub(super) fn order(&self) -> impl Iterator<Item = usize> + use<> {
        let n = self.urls.len();
        let first = self.current.load(Ordering::Relaxed) % n;
        (0..n).map(move |i| (first + i) % n)
    }

    pub(super) fn url(&self, i: usize) -> &Url {
        &self.urls[i % self.urls.len()]
    }

    pub(super) fn len(&self) -> usize {
        self.urls.len()
    }

    /// Remembers host `i` as the one to try first.
    pub(super) fn worked(&self, i: usize) {
        self.current.store(i % self.urls.len(), Ordering::Relaxed);
    }
}

#[async_trait]
impl Provider for Binance {
    fn source(&self) -> &str {
        SOURCE
    }

    async fn instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        self.fetch_instruments().await
    }

    async fn history(
        &self,
        inst: &Instrument,
        tf: Timeframe,
        end_before: Option<i64>,
        limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        self.fetch_history(inst, tf, end_before, limit).await
    }

    fn live(
        &self,
        inst: &Instrument,
        tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        self.live_stream(inst, tf, false)
    }

    fn live_background(
        &self,
        inst: &Instrument,
        tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        self.live_stream(inst, tf, true)
    }

    async fn day_changes(&self, insts: &[Instrument]) -> Result<Vec<DayChange>, ProviderError> {
        self.fetch_day_changes(insts).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts() -> Hosts {
        Hosts::new(vec![Url::parse("ws://127.0.0.1:1").unwrap()])
    }

    #[tokio::test(start_paused = true)]
    async fn the_connection_budget_is_free_until_it_is_used_up() {
        let hosts = hosts();
        let start = Instant::now();
        for _ in 0..CONNECT_BUDGET {
            hosts.connect_slot(false).await;
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
        // The next attempt waits until the oldest one is a whole window old.
        hosts.connect_slot(false).await;
        assert_eq!(start.elapsed(), CONNECT_WINDOW);
    }

    /// Issue 18 with many alerts: 31 background streams that reconnect without end use up
    /// their share, and the chart's stream still connects at once, every time it asks at the
    /// pace of an unreachable exchange (an attempt every 15 s); the total stays in the budget.
    #[tokio::test(start_paused = true)]
    async fn a_chart_stream_does_not_wait_behind_background_streams() {
        let hosts = hosts();
        let log = Arc::new(Mutex::new(Vec::new()));
        let background: Vec<_> = (0..31)
            .map(|_| {
                let (hosts, log) = (hosts.clone(), log.clone());
                tokio::spawn(async move {
                    loop {
                        hosts.connect_slot(true).await;
                        log.lock().unwrap().push(Instant::now());
                        time::sleep(Duration::from_secs(1)).await;
                    }
                })
            })
            .collect();
        // The background streams have been at it for two windows when the chart opens.
        time::sleep(CONNECT_WINDOW * 2).await;
        for _ in 0..(CONNECT_WINDOW * 2).as_secs() / 15 {
            let asked = Instant::now();
            hosts.connect_slot(false).await;
            assert_eq!(asked.elapsed(), Duration::ZERO, "the chart waited");
            log.lock().unwrap().push(Instant::now());
            time::sleep(Duration::from_secs(15)).await;
        }
        background.iter().for_each(|s| s.abort());

        let mut at = log.lock().unwrap().clone();
        at.sort();
        for (i, first) in at.iter().enumerate() {
            let within = at[i..]
                .iter()
                .take_while(|t| **t - *first < CONNECT_WINDOW)
                .count();
            assert!(within <= CONNECT_BUDGET, "{within} attempts in one window");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn background_streams_leave_the_reserve_free() {
        let hosts = hosts();
        let start = Instant::now();
        for _ in 0..CONNECT_BUDGET - CONNECT_RESERVE {
            hosts.connect_slot(true).await;
        }
        assert_eq!(start.elapsed(), Duration::ZERO);
        hosts.connect_slot(true).await;
        assert_eq!(start.elapsed(), CONNECT_WINDOW, "a background stream waits");
    }

    /// Hypothesis 3 of the December review: 32 streams (the engine's `MAX_LIVE_STREAMS`)
    /// that are dropped at once and reconnect as fast as their delays allow passed 300
    /// connections in 5 minutes. With the shared budget no 5 minutes hold more than 200.
    #[tokio::test(start_paused = true)]
    async fn streams_that_reconnect_without_end_stay_inside_the_budget() {
        let hosts = hosts();
        let log = Arc::new(Mutex::new(Vec::new()));
        let streams: Vec<_> = (0..32)
            .map(|_| {
                let (hosts, log) = (hosts.clone(), log.clone());
                tokio::spawn(async move {
                    loop {
                        hosts.connect_slot(false).await;
                        log.lock().unwrap().push(Instant::now());
                        time::sleep(Duration::from_secs(1)).await;
                    }
                })
            })
            .collect();
        time::sleep(CONNECT_WINDOW * 4).await;
        streams.iter().for_each(|s| s.abort());

        let mut at = log.lock().unwrap().clone();
        at.sort();
        assert!(
            at.len() >= 4 * CONNECT_BUDGET,
            "the budget is used: {}",
            at.len()
        );
        for (i, first) in at.iter().enumerate() {
            let within = at[i..]
                .iter()
                .take_while(|t| **t - *first < CONNECT_WINDOW)
                .count();
            assert!(within <= CONNECT_BUDGET, "{within} attempts in one window");
        }
    }
}
