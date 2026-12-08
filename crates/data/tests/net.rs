//! `Net` and `HostGate`: a request, a redirect or a WebSocket connect to an endpoint the
//! gate does not hold is refused before any byte leaves.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

use futures::StreamExt;
use sandchart_core::{Instrument, InstrumentId, Timeframe};
use sandchart_data::net::ConnectError;
use sandchart_data::{Binance, Endpoint, HostGate, Net, Provider, ProviderError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

const STALL: Duration = Duration::from_secs(2);

fn url(server: &MockServer) -> Url {
    Url::parse(&server.uri()).unwrap()
}

fn gate(urls: &[&Url]) -> Arc<HostGate> {
    Arc::new(HostGate::new(urls.iter().map(|u| Endpoint::of(u).unwrap())))
}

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

async fn requests(server: &MockServer) -> usize {
    server.received_requests().await.unwrap().len()
}

/// A TCP listener that counts the connections it gets and answers each with `reply`.
async fn tcp_server(reply: &'static str) -> (Url, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("ws://{}", listener.local_addr().unwrap())).unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 2048];
            let _ = tcp.read(&mut buf).await;
            let _ = tcp.write_all(reply.as_bytes()).await;
        }
    });
    (url, count)
}

#[tokio::test]
async fn a_request_to_an_endpoint_outside_the_gate_is_not_sent() {
    let allowed = MockServer::start().await;
    let other = MockServer::start().await;
    for server in [&allowed, &other] {
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("ok"))
            .mount(server)
            .await;
    }
    let net = Net::new(gate(&[&url(&allowed)]), STALL);

    let refused = net.get(url(&other).join("x").unwrap()).unwrap_err();
    let host = format!("127.0.0.1:{}", other.address().port());
    assert_eq!(
        refused,
        ProviderError::HostNotAllowed { host: host.clone() }
    );
    assert_eq!(
        refused.to_string(),
        format!("{host} is not a host of a module that is on")
    );
    assert_eq!(requests(&other).await, 0);

    let response = net
        .get(url(&allowed).join("x").unwrap())
        .unwrap()
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "ok");
    assert_eq!(requests(&allowed).await, 1);

    // The gate is asked on every request: closing it stops the next one.
    net.gate().set([]);
    assert!(net.get(url(&allowed).join("x").unwrap()).is_err());
    assert_eq!(requests(&allowed).await, 1);
}

#[tokio::test]
async fn a_redirect_is_followed_only_to_an_endpoint_of_the_gate() {
    let first = MockServer::start().await;
    let second = MockServer::start().await;
    let outside = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/inside"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/file", second.uri()).as_str()),
        )
        .mount(&first)
        .await;
    Mock::given(method("GET"))
        .and(path("/outside"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", format!("{}/file", outside.uri()).as_str()),
        )
        .mount(&first)
        .await;
    for server in [&second, &outside] {
        Mock::given(method("GET"))
            .and(path("/file"))
            .respond_with(ResponseTemplate::new(200).set_body_string("file"))
            .mount(server)
            .await;
    }
    let net = Net::new(gate(&[&url(&first), &url(&second)]), STALL);

    let followed = net
        .get(url(&first).join("inside").unwrap())
        .unwrap()
        .send()
        .await
        .unwrap();
    assert_eq!(followed.text().await.unwrap(), "file");

    let refused = net
        .get(url(&first).join("outside").unwrap())
        .unwrap()
        .send()
        .await
        .unwrap_err();
    assert!(refused.is_redirect(), "{refused:?}");
    assert_eq!(requests(&outside).await, 0);
}

#[tokio::test]
async fn a_websocket_outside_the_gate_is_not_connected() {
    let (ws, connections) = tcp_server("HTTP/1.1 400 Bad Request\r\n\r\n").await;
    let net = Net::new(Arc::default(), STALL);
    let err = net.ws(&ws).await.unwrap_err();
    assert!(
        matches!(&err, ConnectError::NotAllowed(ProviderError::HostNotAllowed { host })
            if *host == format!("127.0.0.1:{}", ws.port().unwrap())),
        "{err:?}"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(connections.load(Ordering::SeqCst), 0);
}

/// tokio-tungstenite has no redirect code: an answer other than 101 is an error. If a
/// later version follows redirects, this fails and `Net::ws` must check the target.
#[tokio::test]
async fn a_websocket_handshake_follows_no_redirect() {
    let (target, target_connections) = tcp_server("HTTP/1.1 400 Bad Request\r\n\r\n").await;
    let reply: &'static str = Box::leak(
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\n\r\n",
            target.as_str().replace("ws://", "http://")
        )
        .into_boxed_str(),
    );
    let (ws, connections) = tcp_server(reply).await;
    let net = Net::new(gate(&[&ws, &target]), STALL);
    let err = net.ws(&ws).await.unwrap_err();
    assert!(matches!(err, ConnectError::Failed(_)), "{err:?}");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(connections.load(Ordering::SeqCst), 1);
    assert_eq!(target_connections.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_provider_behind_a_closed_gate_contacts_no_host() {
    let first = MockServer::start().await;
    let second = MockServer::start().await;
    let (ws, connections) = tcp_server("HTTP/1.1 400 Bad Request\r\n\r\n").await;
    let shared = gate(&[&url(&first), &url(&second), &ws]);
    let provider = Binance::with_gate(
        vec![url(&first), url(&second)],
        vec![ws.clone()],
        shared.clone(),
    );
    shared.set([]);

    // Refused at once, and the second host is not tried: it would be refused the same way.
    let err = provider
        .history(&instrument(), Timeframe::H1, None, 10)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ProviderError::HostNotAllowed { .. }),
        "{err:?}"
    );
    assert_eq!(requests(&first).await + requests(&second).await, 0);

    let mut live = provider.live(&instrument(), Timeframe::M1);
    let item = tokio::time::timeout(Duration::from_secs(5), live.next())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(item, Err(ProviderError::HostNotAllowed { .. })),
        "{item:?}"
    );
    assert_eq!(connections.load(Ordering::SeqCst), 0);
}

/// The budget of ADR 0012: asking the gate costs under a microsecond with the endpoints
/// of a dozen modules. Run with `--release -- --ignored perf_`.
#[test]
#[ignore = "timing; run in release"]
fn perf_gate_check() {
    let urls: Vec<Url> = (0..40)
        .map(|i| Url::parse(&format!("https://host{i}.example.com")).unwrap())
        .chain([Url::parse("https://*.files.example.com").unwrap()])
        .collect();
    let gate = HostGate::new(urls.iter().map(|u| Endpoint::of(u).unwrap()));
    let hit = Url::parse("https://host39.example.com/api/v3/klines?symbol=BTCUSDT").unwrap();
    let star = Url::parse("https://a.files.example.com/x").unwrap();
    let miss = Url::parse("https://other.example.com/").unwrap();
    const N: u32 = 300_000;
    let start = std::time::Instant::now();
    for _ in 0..N / 3 {
        assert!(gate.check(std::hint::black_box(&hit)).is_ok());
        assert!(gate.check(std::hint::black_box(&star)).is_ok());
        assert!(gate.check(std::hint::black_box(&miss)).is_err());
    }
    let per_check = start.elapsed() / N;
    assert!(per_check < Duration::from_micros(1), "{per_check:?}");
}
