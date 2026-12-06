//! Binance kline WebSocket stream with reconnect.
//!
//! Contract with the engine: every connection drop (close frame, read error,
//! failed connect) yields exactly one `Err(ProviderError::Network)`, so the
//! engine knows candles may be missing and backfills. The stream owns the
//! socket directly (no spawned task), so dropping it closes the connection.
//!
//! A link can die without a close (a VPN that went away): the stream pings a
//! silent connection and drops it when nothing answers, and while the exchange
//! cannot be reached at all it retries every few seconds, so the chart is live
//! again soon after the network is.

use std::time::Duration;

use futures::{SinkExt, StreamExt, stream, stream::BoxStream};
use sandchart_core::{Instrument, Timeframe};
use tokio::{net::TcpStream, time};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error as WsError, Message},
};
use url::Url;

use crate::{LiveCandle, ProviderError};

use super::{Binance, Hosts, wire::WsEvent};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Silence for this long gets a ping, and silence for as long again means a dead link.
/// Binance answers a ping at once, sends a kline about every 2 s while the pair trades and
/// pings every 20 s itself, so only a pair without trades is ever asked.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest wait before the next attempt while the exchange cannot be reached at all (no
/// route, no answer, a broken handshake). Such attempts never arrive, so they cost nothing
/// of its connection limit, and a short wait finds the network soon after it is back.
const UNREACHABLE_MAX: Duration = Duration::from_secs(5);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Reconnect delays: `initial`, doubling up to `max`.
#[derive(Debug, Clone, Copy)]
pub struct Backoff {
    initial: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    pub fn new(initial: Duration, max: Duration) -> Backoff {
        Backoff {
            initial,
            max,
            next: initial,
        }
    }

    /// The delay to wait now; the following one doubles, capped at `max`.
    fn advance(&mut self) -> Duration {
        let now = self.next;
        self.next = (self.next * 2).min(self.max);
        now
    }

    fn reset(&mut self) {
        self.next = self.initial;
    }
}

struct State {
    /// The stream's URL on each host, in host order.
    urls: Vec<Url>,
    /// The host connected to (or to connect to next).
    host: usize,
    hosts: Hosts,
    inst: Instrument,
    backoff: Backoff,
    idle: Duration,
    socket: Option<Socket>,
    /// The connection was silent for `idle` and has been pinged.
    pinged: bool,
    /// Wait this long before the next connect attempt.
    delay: Option<Duration>,
}

impl State {
    /// The connection is gone. `next_host`: the host failed (could not connect, froze,
    /// broke the link), so the next connect tries the following one; a close by the
    /// server is routine and keeps the host.
    fn dropped(&mut self, err: impl std::fmt::Display, next_host: bool) -> ProviderError {
        self.socket = None;
        self.pinged = false;
        self.delay = Some(self.backoff.advance());
        if next_host && self.urls.len() > 1 {
            self.host = (self.host + 1) % self.urls.len();
        }
        ProviderError::Network(format!("live stream dropped: {err}"))
    }

    /// A connect attempt failed. Unless the exchange answered it (`reached`), the next
    /// one comes after [`UNREACHABLE_MAX`] at the latest.
    fn connect_failed(&mut self, err: impl std::fmt::Display, reached: bool) -> ProviderError {
        let err = self.dropped(err, true);
        if !reached {
            self.delay = self.delay.map(|d| d.min(UNREACHABLE_MAX));
        }
        err
    }
}

impl Binance {
    pub(super) fn live_stream(
        &self,
        inst: &Instrument,
        tf: Timeframe,
    ) -> BoxStream<'static, Result<LiveCandle, ProviderError>> {
        let path = format!(
            "ws/{}@kline_{}",
            inst.id.symbol.to_ascii_lowercase(),
            tf.code()
        );
        let urls = match (0..self.ws.len())
            .map(|i| self.ws.url(i).join(&path))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(urls) => urls,
            Err(e) => {
                let err = ProviderError::Network(format!("bad WebSocket URL: {e}"));
                return stream::once(async { Err(err) }).boxed();
            }
        };
        let state = State {
            host: self.ws.order().next().unwrap_or(0),
            urls,
            hosts: self.ws.clone(),
            inst: inst.clone(),
            backoff: self.backoff,
            idle: self.idle,
            socket: None,
            pinged: false,
            delay: None,
        };
        stream::unfold(state, next_item).boxed()
    }
}

async fn next_item(mut st: State) -> Option<(Result<LiveCandle, ProviderError>, State)> {
    loop {
        let Some(socket) = st.socket.as_mut() else {
            if let Some(delay) = st.delay.take() {
                time::sleep(delay).await;
            }
            let connected =
                time::timeout(CONNECT_TIMEOUT, connect_async(st.urls[st.host].as_str())).await;
            match connected {
                Ok(Ok((socket, _))) => st.socket = Some(socket),
                Ok(Err(e)) => {
                    // Only an HTTP answer to the handshake comes from the exchange itself.
                    let reached = matches!(e, WsError::Http(_));
                    let err = st.connect_failed(e, reached);
                    return Some((Err(err), st));
                }
                Err(_) => {
                    let err = st.connect_failed("connect timed out", false);
                    return Some((Err(err), st));
                }
            }
            continue;
        };
        // Any frame (kline, ping, pong, other text) counts as activity.
        let read = match time::timeout(st.idle, socket.next()).await {
            Ok(read) => {
                st.pinged = false;
                read
            }
            Err(_) if !st.pinged => {
                // Silent: ask. The answer (any frame) must come within another `idle`.
                st.pinged = true;
                match time::timeout(st.idle, socket.send(Message::Ping(Default::default()))).await {
                    Ok(Ok(())) => continue,
                    Ok(Err(e)) => {
                        let err = st.dropped(e, true);
                        return Some((Err(err), st));
                    }
                    Err(_) => {
                        let err = st.dropped("idle timeout", true);
                        return Some((Err(err), st));
                    }
                }
            }
            Err(_) => {
                let err = st.dropped("idle timeout", true);
                return Some((Err(err), st));
            }
        };
        match read {
            Some(Ok(Message::Text(text))) => match WsEvent::parse(text.as_str(), &st.inst) {
                Ok(Some(live)) => {
                    st.backoff.reset();
                    st.hosts.worked(st.host);
                    return Some((Ok(live), st));
                }
                // Not a kline (e.g. a subscription reply).
                Ok(None) => {}
                Err(e) => return Some((Err(e), st)),
            },
            // Pings are answered by tungstenite on the next read/write.
            Some(Ok(Message::Close(_))) => {
                let err = st.dropped("closed by server", false);
                return Some((Err(err), st));
            }
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                let err = st.dropped(e, true);
                return Some((Err(err), st));
            }
            None => {
                let err = st.dropped("connection ended", true);
                return Some((Err(err), st));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use sandchart_core::{Instrument, InstrumentId};

    use super::{Backoff, IDLE_TIMEOUT, State};
    use crate::binance::{Hosts, RECONNECT_INITIAL, RECONNECT_MAX};

    #[test]
    fn backoff_doubles_caps_and_resets() {
        let s = Duration::from_secs;
        let mut b = Backoff::new(s(1), s(30));
        let seq: Vec<_> = (0..7).map(|_| b.advance()).collect();
        assert_eq!(seq, [s(1), s(2), s(4), s(8), s(16), s(30), s(30)]);
        b.reset();
        assert_eq!(b.advance(), s(1));
    }

    /// Issue 18: with the network gone the next attempt is never far away, however long
    /// it has been gone; an exchange that answers and refuses keeps the long delays.
    #[test]
    fn an_unreachable_exchange_is_retried_every_few_seconds() {
        let s = Duration::from_secs;
        let url = url::Url::parse("ws://127.0.0.1:1").unwrap();
        let mut st = State {
            urls: vec![url.clone()],
            host: 0,
            hosts: Hosts::new(vec![url]),
            inst: Instrument {
                id: InstrumentId {
                    source: "binance".into(),
                    symbol: "BTCUSDT".into(),
                },
                base: "BTC".into(),
                quote: "USDT".into(),
                price_scale: 2,
                qty_scale: 5,
            },
            backoff: Backoff::new(RECONNECT_INITIAL, RECONNECT_MAX),
            idle: IDLE_TIMEOUT,
            socket: None,
            pinged: false,
            delay: None,
        };
        let mut delays = |reached: bool, n: usize| -> Vec<Duration> {
            (0..n)
                .map(|_| {
                    st.connect_failed("down", reached);
                    st.delay.take().unwrap()
                })
                .collect()
        };
        assert_eq!(delays(false, 6), [s(1), s(2), s(4), s(5), s(5), s(5)]);
        // The exchange answers again, with a refusal: the delays are the long ones.
        assert_eq!(delays(true, 2), [s(30), s(30)]);
    }

    /// Known defect: every stream reconnects on the same schedule (no random spread, no
    /// budget shared by the streams), so when the exchange takes connections and drops them
    /// at once, the streams the engine allows together pass Binance's limit of 300
    /// connections per 5 minutes per IP. Asserts today's count; a fix (a spread plus a shared
    /// budget, or one combined stream) must bring the product under the limit.
    #[test]
    fn known_defect_reconnects_of_every_stream_can_pass_the_connection_limit() {
        const LIMIT: usize = 300;
        const WINDOW: Duration = Duration::from_secs(300);
        // `sandchart_engine::MAX_LIVE_STREAMS`.
        const STREAMS: usize = 32;
        let mut b = Backoff::new(RECONNECT_INITIAL, RECONNECT_MAX);
        let (mut at, mut attempts) = (Duration::ZERO, 0);
        // An attempt that is dropped at once costs no time: only the delays pace it.
        while at < WINDOW {
            attempts += 1;
            at += b.advance();
        }
        // At 0, 1, 3, 7 and 15 s, then every 30 s from 31 s to 271 s.
        assert_eq!(attempts, 14);
        assert!(STREAMS * attempts > LIMIT, "448 attempts against 300");
    }
}
