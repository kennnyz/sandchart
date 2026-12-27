//! Публичные котировки спота и бессрочных фьючерсов Lighter.

mod rest;
mod wire;
mod ws;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use futures::stream::BoxStream;
use sandchart_core::module::{Host, ModuleDef, Role, Scheme, Switch};
use sandchart_core::{Candle, Instrument, Timeframe};
use tokio::sync::Mutex;
use url::Url;

use self::rest::MarketCache;
use crate::{DayChange, HostGate, LiveCandle, Net, Provider, ProviderError};

const SOURCE: &str = "lighter";
const HOST: &str = "mainnet.zklighter.elliot.ai";
const TIMEOUT: Duration = Duration::from_secs(10);

pub const MODULE: ModuleDef = ModuleDef {
    id: SOURCE,
    rev: 1,
    switch: Switch::OptIn,
    hosts: &[
        Host {
            scheme: Scheme::Https,
            name: HOST,
            port: 443,
            role: Role::Primary,
            purpose: "market_data",
        },
        Host {
            scheme: Scheme::Wss,
            name: HOST,
            port: 443,
            role: Role::Primary,
            purpose: "live_candles",
        },
    ],
    sources: &[SOURCE],
};

#[derive(Clone)]
pub struct Lighter {
    net: Net,
    rest: Url,
    ws: Url,
    markets: Arc<Mutex<MarketCache>>,
}

impl Lighter {
    pub fn new(net: Net, rest: Url, ws: Url) -> Self {
        Self {
            net,
            rest,
            ws,
            markets: Arc::default(),
        }
    }

    pub fn behind(gate: Arc<HostGate>) -> Self {
        Self::new(
            Net::new(gate, TIMEOUT),
            Url::parse(&format!("https://{HOST}/")).expect("static URL"),
            Url::parse(&format!("wss://{HOST}/stream?readonly=true")).expect("static URL"),
        )
    }
}

#[async_trait]
impl Provider for Lighter {
    fn source(&self) -> &str {
        SOURCE
    }

    async fn instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        Ok(self
            .markets()
            .await?
            .values()
            .map(|market| market.instrument.clone())
            .collect())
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
        self.live_stream(inst.clone(), tf)
    }

    async fn day_changes(&self, insts: &[Instrument]) -> Result<Vec<DayChange>, ProviderError> {
        if insts.is_empty() {
            return Ok(vec![]);
        }
        let markets = self.markets().await?;
        Ok(insts
            .iter()
            .filter_map(|inst| markets.get(&inst.id.symbol)?.day_change(inst))
            .collect())
    }
}

fn base_timeframe(tf: Timeframe) -> Timeframe {
    use Timeframe::*;
    match tf {
        M3 => M1,
        H2 | H6 => H1,
        H8 => H4,
        D3 | W1 | Mn1 => D1,
        _ => tf,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
