use std::collections::{BTreeMap, VecDeque};
use std::time::Duration;

use futures::stream::{self, BoxStream};
use futures::{SinkExt, StreamExt};
use sandchart_core::aggregate::aggregate_buckets;
use sandchart_core::{Candle, Instrument, Timeframe};
use serde::Deserialize;
use tokio::time::{self, Instant};
use tokio_tungstenite::tungstenite::Message;

use super::wire::CandleRow;
use super::{Lighter, TIMEOUT, base_timeframe};
use crate::net::{ConnectError, Socket};
use crate::{LiveCandle, ProviderError};

const KEEPALIVE: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_RETRY_S: u64 = 30;

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    channel: String,
    #[serde(default)]
    timestamp: i64,
    #[serde(default)]
    candles: Vec<CandleRow>,
    error: Option<serde_json::Value>,
}

struct Live {
    provider: Lighter,
    inst: Instrument,
    tf: Timeframe,
    base: Timeframe,
    market: Option<u32>,
    socket: Option<Socket>,
    last_frame: Instant,
    next_ping: Instant,
    retry_s: u64,
    bucket: Option<i64>,
    parts: BTreeMap<i64, Candle>,
    ready: VecDeque<LiveCandle>,
}

impl Lighter {
    pub(super) fn live_stream(
        &self,
        inst: Instrument,
        tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        let state = Live {
            provider: self.clone(),
            inst,
            tf,
            base: base_timeframe(tf),
            market: None,
            socket: None,
            last_frame: Instant::now(),
            next_ping: Instant::now(),
            retry_s: 0,
            bucket: None,
            parts: BTreeMap::new(),
            ready: VecDeque::new(),
        };
        stream::unfold(state, |mut state| async move {
            let item = state.next().await;
            if item.is_err() {
                state.socket = None;
                state.bucket = None;
                state.parts.clear();
                state.ready.clear();
                state.retry_s = match &item {
                    Err(ProviderError::RateLimited { retry_after_s }) => *retry_after_s,
                    _ => (state.retry_s * 2).clamp(1, MAX_RETRY_S),
                };
            } else {
                state.retry_s = 0;
            }
            Some((item, state))
        })
        .boxed()
    }
}

impl Live {
    async fn connect(&mut self) -> Result<(), ProviderError> {
        time::sleep(Duration::from_secs(self.retry_s)).await;
        let market = self.provider.market_id(&self.inst).await?;
        let mut socket = time::timeout(TIMEOUT, self.provider.net.ws(&self.provider.ws))
            .await
            .map_err(network)?
            .map_err(|e| match e {
                ConnectError::NotAllowed(e) => e,
                ConnectError::Failed(e) => network(e),
            })?;
        let subscribe = serde_json::json!({
            "type": "subscribe",
            "channel": format!("candle/{market}/{}", self.base.code()),
        });
        send(&mut socket, Message::Text(subscribe.to_string().into())).await?;
        self.market = Some(market);
        self.last_frame = Instant::now();
        self.next_ping = self.last_frame + KEEPALIVE;
        self.socket = Some(socket);
        Ok(())
    }

    async fn next(&mut self) -> Result<LiveCandle, ProviderError> {
        if self.socket.is_none() {
            self.connect().await?;
        }
        let market = self.market.expect("connected market");
        let channel = format!("candle:{market}:{}", self.base.code());
        loop {
            if let Some(candle) = self.ready.pop_front() {
                return Ok(candle);
            }
            let socket = self.socket.as_mut().expect("connected socket");
            let message = tokio::select! {
                () = time::sleep_until(self.last_frame + IDLE_TIMEOUT) => {
                    return Err(network("Lighter stream was silent"));
                }
                () = time::sleep_until(self.next_ping) => {
                    send(socket, Message::Ping(Default::default())).await?;
                    self.next_ping = Instant::now() + KEEPALIVE;
                    continue;
                }
                result = socket.next() => result,
            };
            self.last_frame = Instant::now();
            let message = message
                .ok_or_else(|| network("Lighter stream ended"))?
                .map_err(network)?;
            let text = match message {
                Message::Text(text) => text,
                Message::Close(_) => return Err(network("Lighter closed the stream")),
                _ => continue,
            };
            let event: Event = serde_json::from_str(text.as_str())
                .map_err(|e| ProviderError::Parse(format!("Lighter stream: {e}")))?;
            if let Some(error) = event.error {
                return Err(network(error));
            }
            match event.kind.as_str() {
                "ping" => send(socket, Message::Text(r#"{"type":"pong"}"#.into())).await?,
                "error" => return Err(network(text)),
                "subscribed/candle" | "update/candle" if event.channel == channel => {
                    self.add_event(market, event).await?;
                }
                _ => {}
            }
        }
    }

    async fn add_event(&mut self, market: u32, event: Event) -> Result<(), ProviderError> {
        let mut candles = event
            .candles
            .into_iter()
            .map(|c| c.into_candle(&self.inst))
            .collect::<Result<Vec<_>, _>>()?;
        candles.sort_by_key(|c| c.open_time);
        let mut changed = false;
        for candle in candles {
            let bucket = self.tf.bucket_start(candle.open_time);
            if self.bucket.is_some_and(|previous| bucket < previous) {
                continue;
            }

            if self.bucket != Some(bucket) {
                self.emit(true)?;
                // История восстанавливает начало старшей свечи, если подписались
                // в середине её интервала. Обновления WS заменяют базовую свечу целиком.
                self.parts = if self.base != self.tf && candle.open_time > bucket {
                    self.provider
                        .native_history(&self.inst, market, self.base, bucket, candle.open_time)
                        .await?
                        .into_iter()
                        .map(|c| (c.open_time, c))
                        .collect()
                } else {
                    BTreeMap::new()
                };
                self.bucket = Some(bucket);
            }

            self.parts.insert(candle.open_time, candle);
            changed = true;
        }

        if changed && let Some(bucket) = self.bucket {
            self.emit(event.timestamp >= self.tf.close_time(bucket))?;
        }
        Ok(())
    }

    fn emit(&mut self, closed: bool) -> Result<(), ProviderError> {
        if self.parts.is_empty() {
            return Ok(());
        }
        let parts: Vec<_> = self.parts.values().copied().collect();
        let bars = aggregate_buckets(&parts, self.tf).map_err(ProviderError::Parse)?;
        if let Some(candle) = bars.into_iter().next() {
            self.ready.push_back(LiveCandle { candle, closed });
        }
        if closed {
            self.parts.clear();
            self.bucket = None;
        }
        Ok(())
    }
}

async fn send(socket: &mut Socket, message: Message) -> Result<(), ProviderError> {
    time::timeout(TIMEOUT, socket.send(message))
        .await
        .map_err(network)?
        .map_err(network)
}

fn network(error: impl std::fmt::Display) -> ProviderError {
    ProviderError::Network(error.to_string())
}
