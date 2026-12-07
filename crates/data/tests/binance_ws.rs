// tungstenite handshake callback signature
#![allow(clippy::result_large_err)]
// The local test server names the socket it accepts; the provider connects through `Net`.
#![allow(clippy::disallowed_types)]

use std::time::Duration;

use futures::{Stream, StreamExt};
use sandchart_core::{Instrument, InstrumentId, Timeframe};
use sandchart_data::{Binance, LiveCandle, Provider, ProviderError};
use tokio::{net::TcpListener, sync::mpsc, time::timeout};
use tokio_tungstenite::{accept_hdr_async, tungstenite::Message};
use url::Url;

fn instrument() -> Instrument {
    Instrument {
        id: InstrumentId {
            source: "binance".into(),
            symbol: "BTCUSDT".into(),
        },
        base: "BTC".into(),
        quote: "USDT".into(),
        price_scale: 2,
        qty_scale: 5,
    }
}

fn kline(t: i64, close: &str, closed: bool) -> String {
    format!(
        r#"{{"e":"kline","E":1,"s":"BTCUSDT","k":{{"t":{t},"T":{},"s":"BTCUSDT","i":"1m","o":"100.00","h":"102.50","l":"99.10","c":"{close}","v":"1.50000","x":{closed}}}}}"#,
        t + 59_999
    )
}

/// Local WebSocket server. Each accepted connection runs `script`, which
/// gets the request path and the socket; the server reports every
/// connection end on `ended`.
struct Server {
    url: Url,
    paths: mpsc::UnboundedReceiver<String>,
    ended: mpsc::UnboundedReceiver<()>,
}

async fn serve<F, Fut>(script: F) -> Server
where
    F: Fn(usize, tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) -> Fut
        + Send
        + Sync
        + 'static,
    Fut: std::future::Future<Output = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>>
        + Send
        + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    let (paths_tx, paths) = mpsc::unbounded_channel();
    let (ended_tx, ended) = mpsc::unbounded_channel();
    let script = std::sync::Arc::new(script);
    tokio::spawn(async move {
        let mut n = 0;
        while let Ok((tcp, _)) = listener.accept().await {
            let paths_tx = paths_tx.clone();
            let ended_tx = ended_tx.clone();
            let script = script.clone();
            let index = n;
            n += 1;
            tokio::spawn(async move {
                let ws = accept_hdr_async(tcp, |req: &_, resp| {
                    let req: &tokio_tungstenite::tungstenite::handshake::server::Request = req;
                    paths_tx.send(req.uri().path().to_string()).ok();
                    Ok(resp)
                })
                .await
                .unwrap();
                let mut ws = script(index, ws).await;
                // Wait until the peer is gone.
                while let Some(Ok(_)) = ws.next().await {}
                ended_tx.send(()).ok();
            });
        }
    });
    Server { url, paths, ended }
}

fn provider(ws: Url) -> Binance {
    Binance::new(Url::parse("http://127.0.0.1:1").unwrap(), ws)
        .with_reconnect_backoff(Duration::from_millis(10), Duration::from_millis(40))
}

async fn next<S: Stream<Item = Result<LiveCandle, ProviderError>> + Unpin>(
    s: &mut S,
) -> Result<LiveCandle, ProviderError> {
    timeout(Duration::from_secs(5), s.next())
        .await
        .expect("stream timed out")
        .expect("stream ended")
}

#[tokio::test]
async fn parses_kline_message() {
    use futures::SinkExt;
    let mut server = serve(|_, mut ws| async move {
        ws.send(Message::text(r#"{"result":null,"id":1}"#))
            .await
            .unwrap();
        ws.send(Message::text(kline(60_000, "101.25", false)))
            .await
            .unwrap();
        ws.send(Message::text(kline(60_000, "101.30", true)))
            .await
            .unwrap();
        ws
    })
    .await;
    let p = provider(server.url.clone());
    let mut s = p.live(&instrument(), Timeframe::M1);

    let a = next(&mut s).await.unwrap();
    assert!(!a.closed);
    assert_eq!(a.candle.open_time, 60_000);
    assert_eq!(a.candle.open, 10_000);
    assert_eq!(a.candle.high, 10_250);
    assert_eq!(a.candle.low, 9_910);
    assert_eq!(a.candle.close, 10_125);
    assert_eq!(a.candle.volume, 150_000);
    let b = next(&mut s).await.unwrap();
    assert!(b.closed);
    assert_eq!(b.candle.close, 10_130);

    assert_eq!(server.paths.recv().await.unwrap(), "/ws/btcusdt@kline_1m");
}

#[tokio::test]
async fn reconnects_after_server_close() {
    use futures::SinkExt;
    let server = serve(|n, mut ws| async move {
        ws.send(Message::text(kline(
            60_000 * (n as i64 + 1),
            "101.00",
            false,
        )))
        .await
        .unwrap();
        if n == 0 {
            ws.close(None).await.unwrap();
        }
        ws
    })
    .await;
    let p = provider(server.url.clone());
    let mut s = p.live(&instrument(), Timeframe::M1);

    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 60_000);
    assert!(matches!(next(&mut s).await, Err(ProviderError::Network(_))));
    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 120_000);
}

#[tokio::test]
async fn connect_failure_yields_one_error_per_attempt() {
    // Nothing listens on port 1.
    let p = provider(Url::parse("ws://127.0.0.1:1").unwrap());
    let mut s = p.live(&instrument(), Timeframe::M1);
    for _ in 0..3 {
        assert!(matches!(next(&mut s).await, Err(ProviderError::Network(_))));
    }
}

#[tokio::test]
async fn drop_closes_socket() {
    use futures::SinkExt;
    let mut server = serve(|_, mut ws| async move {
        ws.send(Message::text(kline(60_000, "101.00", false)))
            .await
            .unwrap();
        ws
    })
    .await;
    let p = provider(server.url.clone());
    let mut s = p.live(&instrument(), Timeframe::M1);
    next(&mut s).await.unwrap();
    drop(s);
    timeout(Duration::from_secs(1), server.ended.recv())
        .await
        .expect("server did not see the connection end")
        .unwrap();
}

/// Issue 18: a link that died without a close (a VPN that went away) must be noticed in a
/// few seconds, not after a minute of waiting for the server's next ping.
#[tokio::test]
async fn a_dead_link_is_dropped_when_a_ping_gets_no_answer() {
    use futures::SinkExt;
    // Connection 0 sends one kline and then neither reads nor writes, like a peer behind a
    // link that is gone: the client's ping is never answered.
    let server = serve(|n, mut ws| async move {
        ws.send(Message::text(kline(
            60_000 * (n as i64 + 1),
            "101.00",
            false,
        )))
        .await
        .unwrap();
        if n == 0 {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
        ws
    })
    .await;
    let idle = Duration::from_millis(100);
    let p = provider(server.url.clone()).with_idle_timeout(idle);
    let mut s = p.live(&instrument(), Timeframe::M1);

    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 60_000);
    let silent = std::time::Instant::now();
    assert!(matches!(next(&mut s).await, Err(ProviderError::Network(_))));
    // One idle time until the ping, one more for its answer.
    assert!(silent.elapsed() >= idle * 2, "{:?}", silent.elapsed());
    assert!(silent.elapsed() < idle * 10, "{:?}", silent.elapsed());
    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 120_000);
}

/// A pair without trades sends nothing between the server's pings: the client's own ping
/// shows the link is alive, and the connection stays.
#[tokio::test]
async fn a_quiet_stream_that_answers_the_ping_stays_connected() {
    use futures::SinkExt;
    let mut server = serve(|_, mut ws| async move {
        ws.send(Message::text(kline(60_000, "101.00", false)))
            .await
            .unwrap();
        // Quiet for six idle times, answering pings (tungstenite does on a read).
        let quiet = tokio::time::Instant::now() + Duration::from_millis(600);
        while let Ok(Some(Ok(_))) = tokio::time::timeout_at(quiet, ws.next()).await {}
        ws.send(Message::text(kline(120_000, "101.00", false)))
            .await
            .unwrap();
        ws
    })
    .await;
    let p = provider(server.url.clone()).with_idle_timeout(Duration::from_millis(100));
    let mut s = p.live(&instrument(), Timeframe::M1);

    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 60_000);
    assert_eq!(next(&mut s).await.unwrap().candle.open_time, 120_000);
    server.paths.recv().await.unwrap();
    assert!(
        server.paths.try_recv().is_err(),
        "one connection served both"
    );
}

#[tokio::test]
async fn an_unreachable_host_is_left_for_the_next_one() {
    use futures::SinkExt;
    let mut server = serve(|_, mut ws| async move {
        ws.send(Message::text(kline(60_000, "101.25", false)))
            .await
            .unwrap();
        ws
    })
    .await;
    let p = Binance::with_hosts(
        vec![Url::parse("http://127.0.0.1:1").unwrap()],
        vec![Url::parse("ws://127.0.0.1:1").unwrap(), server.url.clone()],
    )
    .with_reconnect_backoff(Duration::from_millis(10), Duration::from_millis(40));
    let mut s = p.live(&instrument(), Timeframe::M1);

    // The first host refuses: one drop is reported, then the second host serves.
    assert!(matches!(next(&mut s).await, Err(ProviderError::Network(_))));
    let live = next(&mut s).await.unwrap();
    assert_eq!(live.candle.open_time, 60_000);
    assert_eq!(server.paths.recv().await.unwrap(), "/ws/btcusdt@kline_1m");

    // A new stream of the provider starts on the host that worked.
    let mut again = p.live(&instrument(), Timeframe::M1);
    assert!(next(&mut again).await.is_ok());
}
