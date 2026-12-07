//! Several Binance hosts: a host that freezes, answers with something else than the
//! data, or fails on its own side is left for the next one, which then stays current.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use sandchart_core::{Instrument, InstrumentId, Timeframe};
use sandchart_data::{Binance, Provider, ProviderError};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

const KLINES: &str = include_str!("fixtures/klines_btcusdt_1h.json");
const STALL: Duration = Duration::from_millis(300);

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

fn provider(rest: Vec<Url>) -> Binance {
    Binance::with_hosts(rest, vec![Url::parse("ws://127.0.0.1:1").unwrap()])
        .with_stall_timeout(STALL)
}

fn url(server: &MockServer) -> Url {
    Url::parse(&server.uri()).unwrap()
}

async fn klines_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/klines"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(KLINES.as_bytes().to_vec(), "application/json"),
        )
        .mount(&server)
        .await;
    server
}

/// A host that answers 200 with the start of a long JSON body and then sends nothing,
/// like a link frozen after ~16 KB. Counts the connections it accepted.
async fn frozen_host() -> (Url, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tcp.read(&mut buf).await;
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 178848\r\n\r\n[";
                let _ = tcp.write_all(head.as_bytes()).await;
                let _ = tcp.write_all(&vec![b' '; 16 * 1024]).await;
                // Hold the connection open without sending more.
                tokio::time::sleep(Duration::from_secs(60)).await;
            });
        }
    });
    (url, accepted)
}

#[tokio::test]
async fn frozen_host_is_left_for_the_next_and_the_next_stays_current() {
    let (frozen, accepted) = frozen_host().await;
    let good = klines_server().await;
    let p = provider(vec![frozen, url(&good)]);

    let started = Instant::now();
    let candles = p
        .history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap();
    assert!(!candles.is_empty());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the stall timeout decides, not the request timeout"
    );
    assert_eq!(accepted.load(Ordering::SeqCst), 1);

    // The working host is tried first from now on: the frozen one is not asked again.
    p.history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    assert_eq!(good.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_page_in_place_of_the_data_is_left_for_the_next_host() {
    let stub = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(b"<html>blocked</html>".to_vec(), "text/html"),
        )
        .mount(&stub)
        .await;
    let good = klines_server().await;

    let candles = provider(vec![url(&stub), url(&good)])
        .history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap();
    assert!(!candles.is_empty());
}

#[tokio::test]
async fn server_errors_and_region_blocks_are_left_for_the_next_host() {
    for status in [503, 451] {
        let bad = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&bad)
            .await;
        let good = klines_server().await;
        let result = provider(vec![url(&bad), url(&good)])
            .history(&instrument(), Timeframe::H1, None, 1000)
            .await;
        assert!(result.is_ok(), "HTTP {status} should move to the next host");
    }
}

#[tokio::test]
async fn a_rate_limit_or_a_bad_request_stays_on_the_host() {
    for (status, expect_rate_limit) in [(429, true), (400, false)] {
        let first = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&first)
            .await;
        let second = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&second)
            .await;
        let err = provider(vec![url(&first), url(&second)])
            .history(&instrument(), Timeframe::H1, None, 1000)
            .await
            .unwrap_err();
        assert_eq!(
            matches!(err, ProviderError::RateLimited { .. }),
            expect_rate_limit,
            "{err}"
        );
        assert!(matches!(
            err,
            ProviderError::RateLimited { .. } | ProviderError::Http { status: 400, .. }
        ));
    }
}

#[tokio::test]
async fn when_every_host_fails_the_current_hosts_error_is_returned() {
    let first = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&first)
        .await;
    let second = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(451))
        .mount(&second)
        .await;
    let err = provider(vec![url(&first), url(&second)])
        .history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProviderError::Http { status: 503, .. }),
        "{err}"
    );
}

/// A host that answers the first request of every connection and nothing after it, like a
/// kept connection whose link died while it sat unused (a VPN that went away and came
/// back). Counts the connections it accepted.
async fn host_with_dying_connections() -> (Url, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            counter.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tcp.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                    KLINES.len()
                );
                let _ = tcp.write_all(head.as_bytes()).await;
                let _ = tcp.write_all(KLINES.as_bytes()).await;
                // Later requests on this connection are read and never answered.
                while matches!(tcp.read(&mut buf).await, Ok(n) if n > 0) {}
            });
        }
    });
    (url, accepted)
}

/// Issue 18: the first request after the network came back must not wait out the stall
/// timeout on a connection kept from before.
#[tokio::test]
async fn a_connection_kept_unused_for_a_while_is_not_trusted() {
    let (host, accepted) = host_with_dying_connections().await;
    let p = provider(vec![host]);
    p.history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap();
    assert_eq!(accepted.load(Ordering::SeqCst), 1);

    tokio::time::sleep(STALL).await;
    let started = Instant::now();
    let candles = p
        .history(&instrument(), Timeframe::H1, None, 1000)
        .await
        .unwrap();
    assert!(!candles.is_empty());
    assert!(started.elapsed() < STALL, "{:?}", started.elapsed());
    assert_eq!(accepted.load(Ordering::SeqCst), 2, "a new connection");
}
