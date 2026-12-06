//! Binance spot market data (public endpoints, no keys).

mod rest;
mod wire;
mod ws;

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use futures::stream::BoxStream;
use sandchart_core::{Candle, Instrument, Timeframe};
use url::Url;

use crate::{DayChange, LiveCandle, Provider, ProviderError};

const SOURCE: &str = "binance";
/// Binance serves the same public market data from several hosts (Spot API docs:
/// "General API Information" and "Market Data Only"). The first is the market-data-only
/// host Binance recommends for public data; the others are the main API's base
/// endpoints, `api1`-`api4` last as the docs call them less stable. They are tried in
/// turn when a network cuts or freezes the first (Russian ISPs freeze `binance.vision`
/// after ~16 KB of a response while the main API works).
const REST_HOSTS: [&str; 7] = [
    "https://data-api.binance.vision",
    "https://api.binance.com",
    "https://api-gcp.binance.com",
    "https://api1.binance.com",
    "https://api2.binance.com",
    "https://api3.binance.com",
    "https://api4.binance.com",
];
/// Market streams: the market-data-only host, then the main stream host on both ports
/// the docs list (some networks only let 443 through).
const WS_HOSTS: [&str; 3] = [
    "wss://data-stream.binance.vision",
    "wss://stream.binance.com:9443",
    "wss://stream.binance.com:443",
];
const TIMEOUT: Duration = Duration::from_secs(10);
/// No byte for this long means a frozen connection: give up on it and try the next host.
const STALL_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_INITIAL: Duration = Duration::from_secs(1);
const RECONNECT_MAX: Duration = Duration::from_secs(30);

pub struct Binance {
    rest: Hosts,
    ws: Hosts,
    http: reqwest::Client,
    backoff: ws::Backoff,
    idle: Duration,
}

impl Binance {
    pub fn new(rest_base: Url, ws_base: Url) -> Binance {
        Binance::with_hosts(vec![rest_base], vec![ws_base])
    }

    /// Several equivalent hosts, tried in order; the one that last worked is tried first.
    ///
    /// # Panics
    /// If either list is empty.
    pub fn with_hosts(rest: Vec<Url>, ws: Vec<Url>) -> Binance {
        Binance {
            rest: Hosts::new(rest),
            ws: Hosts::new(ws),
            http: http_client(STALL_TIMEOUT),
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
        self.http = http_client(stall);
        self
    }

    /// Override how long the live stream may stay silent before it is pinged; as long
    /// again without an answer and it is treated as dropped (default 5 s).
    pub fn with_idle_timeout(mut self, idle: Duration) -> Binance {
        self.idle = idle;
        self
    }

    pub fn default_hosts() -> Binance {
        let parse = |hosts: &[&str]| {
            hosts
                .iter()
                .map(|h| Url::parse(h).expect("static URL"))
                .collect()
        };
        Binance::with_hosts(parse(&REST_HOSTS), parse(&WS_HOSTS))
    }
}

/// A kept connection that sat unused for half the stall timeout is not used again: its
/// link may have died meanwhile (a VPN that went away), and a request on it would wait out
/// the whole stall timeout. Requests in a row, as when paging, still share one connection.
fn http_client(stall: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .read_timeout(stall)
        .pool_idle_timeout(stall / 2)
        .user_agent(concat!("sandchart/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("HTTP client with static configuration must build")
}

/// Equivalent base URLs and the index of the one to try first, shared by every request
/// and stream of the provider so a working host sticks.
#[derive(Clone)]
pub(super) struct Hosts {
    urls: Arc<[Url]>,
    current: Arc<AtomicUsize>,
}

impl Hosts {
    fn new(urls: Vec<Url>) -> Hosts {
        assert!(!urls.is_empty(), "at least one host");
        Hosts {
            urls: urls.into(),
            current: Arc::new(AtomicUsize::new(0)),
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
        self.live_stream(inst, tf)
    }

    async fn day_changes(&self, insts: &[Instrument]) -> Result<Vec<DayChange>, ProviderError> {
        self.fetch_day_changes(insts).await
    }
}
