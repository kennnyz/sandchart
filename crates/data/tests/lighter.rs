use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use sandchart_core::Timeframe;
use sandchart_data::{Endpoint, HostGate, Lighter, Net, Provider, ProviderError};
use serde_json::value::RawValue;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::{accept_async, tungstenite::Message};
use url::Url;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const MARKET: &str = "/api/v1/orderBookDetails";
const CANDLES: &str = "/api/v1/candles";
const LAST: i64 = 1_798_371_780_000;

fn provider(rest: &MockServer, ws: Url) -> (Lighter, Arc<HostGate>) {
    let rest = Url::parse(&rest.uri()).unwrap();
    let gate = Arc::new(HostGate::new(
        [&rest, &ws].into_iter().filter_map(Endpoint::of),
    ));
    (
        Lighter::new(
            Net::new(Arc::clone(&gate), Duration::from_secs(2)),
            rest,
            ws,
        ),
        gate,
    )
}

async fn markets(rest: &MockServer) {
    Mock::given(method("GET"))
        .and(path(MARKET))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            include_str!("fixtures/lighter_markets.json"),
            "application/json",
        ))
        .expect(1)
        .mount(rest)
        .await;
}

#[tokio::test]
async fn lists_active_spot_and_perps_with_exact_quotes() {
    let rest = MockServer::start().await;
    markets(&rest).await;
    let (lighter, _) = provider(&rest, Url::parse("ws://127.0.0.1:1").unwrap());

    let pairs = lighter.instruments().await.unwrap();
    assert_eq!(
        pairs
            .iter()
            .map(|p| p.id.symbol.as_str())
            .collect::<Vec<_>>(),
        ["BTC-PERP", "UNI-USDC"]
    );
    assert_eq!(
        (pairs[0].base.as_str(), pairs[0].quote.as_str()),
        ("BTC", "USD")
    );
    assert_eq!(
        (pairs[1].base.as_str(), pairs[1].quote.as_str()),
        ("UNI", "USDC")
    );
    let quotes = lighter.day_changes(&pairs).await.unwrap();
    assert_eq!((quotes[0].last, quotes[0].change_bp), (498_218, -185));
    assert_eq!((quotes[1].last, quotes[1].change_bp), (46_573, 389));
}

#[tokio::test]
async fn history_uses_seconds_and_an_exclusive_end() {
    let rest = MockServer::start().await;
    markets(&rest).await;
    Mock::given(method("GET"))
        .and(path(CANDLES))
        .and(query_param("market_id", "1"))
        .and(query_param("resolution", "1m"))
        .and(query_param("start_timestamp", "1798371660"))
        .and(query_param("end_timestamp", "1798371780"))
        .and(query_param("count_back", "2"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            include_str!("fixtures/lighter_candles.json"),
            "application/json",
        ))
        .expect(1)
        .mount(&rest)
        .await;
    let (lighter, _) = provider(&rest, Url::parse("ws://127.0.0.1:1").unwrap());
    let pairs = lighter.instruments().await.unwrap();
    let bars = lighter
        .history(&pairs[0], Timeframe::M1, Some(LAST), 2)
        .await
        .unwrap();
    assert_eq!(
        bars.iter().map(|c| c.open_time).collect::<Vec<_>>(),
        [LAST - 120_000, LAST - 60_000]
    );
    assert_eq!(
        (bars[0].open, bars[0].high, bars[0].volume),
        (498_024, 498_120, 406_181)
    );
    assert_eq!(bars[1].close, 498_218);
}

#[tokio::test]
async fn history_fetches_multiple_pages_and_aggregates_missing_intervals() {
    let rest = MockServer::start().await;
    markets(&rest).await;
    let before = Timeframe::M3.bucket_start(LAST);
    let recent_end = before / 1000;
    let first_start = recent_end - 499 * 60;
    let old_start = recent_end - 501 * 60;
    for (start, end) in [(first_start, recent_end), (old_start, first_start)] {
        let bars: Vec<_> = (start..end)
            .step_by(60)
            .map(|t| json!({"t":t * 1000, "o":1, "h":2, "l":1, "c":2, "v":0.001}))
            .collect();
        Mock::given(method("GET"))
            .and(path(CANDLES))
            .and(query_param("market_id", "1"))
            .and(query_param("resolution", "1m"))
            .and(query_param("start_timestamp", start.to_string()))
            .and(query_param("end_timestamp", end.to_string()))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"code":200,"c":bars})))
            .expect(1)
            .mount(&rest)
            .await;
    }
    let (lighter, _) = provider(&rest, Url::parse("ws://127.0.0.1:1").unwrap());
    let instrument = lighter.instruments().await.unwrap().remove(0);
    let bars = lighter
        .history(&instrument, Timeframe::M3, Some(before), 167)
        .await
        .unwrap();
    assert_eq!(bars.len(), 167);
    assert_eq!(bars[0].open_time, old_start * 1000);
    assert_eq!(bars.last().unwrap().open_time, before - 180_000);
    assert!(
        bars.iter()
            .all(|c| (c.open, c.high, c.low, c.close, c.volume) == (10, 20, 10, 20, 300))
    );
}

#[tokio::test]
async fn a_closed_gate_refuses_market_data_before_any_request() {
    let rest = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MARKET))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&rest)
        .await;
    let (lighter, gate) = provider(&rest, Url::parse("ws://127.0.0.1:1").unwrap());
    gate.set([]);
    assert!(matches!(
        lighter.instruments().await,
        Err(ProviderError::HostNotAllowed { .. })
    ));
}

#[tokio::test]
async fn live_subscribes_and_replaces_cumulative_candles_until_rollover() {
    let rest = MockServer::start().await;
    markets(&rest).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!(
        "ws://{}/stream?readonly=true",
        listener.local_addr().unwrap()
    ))
    .unwrap();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut ws = accept_async(tcp).await.unwrap();
        let subscribe = ws.next().await.unwrap().unwrap().into_text().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(subscribe.as_str()).unwrap(),
            json!({"type":"subscribe","channel":"candle/1/1m"})
        );
        ws.send(Message::Text(r#"{"type":"ping"}"#.into()))
            .await
            .unwrap();
        let pong = ws.next().await.unwrap().unwrap().into_text().unwrap();
        assert_eq!(pong.as_str(), r#"{"type":"pong"}"#);
        for event in
            serde_json::from_str::<Vec<&RawValue>>(include_str!("fixtures/lighter_ws.json"))
                .unwrap()
        {
            ws.send(Message::Text(event.get().into())).await.unwrap();
        }
    });
    let (lighter, _) = provider(&rest, url);
    let inst = lighter.instruments().await.unwrap().remove(0);
    let mut stream = lighter.live(&inst, Timeframe::M1);
    let samples = timeout(Duration::from_secs(5), async {
        let mut samples = Vec::new();
        for _ in 0..4 {
            samples.push(stream.next().await.unwrap().unwrap());
        }
        samples
    })
    .await
    .unwrap();
    assert_eq!(
        (
            samples[0].candle.close,
            samples[0].candle.volume,
            samples[0].closed
        ),
        (498_218, 353_940, false)
    );
    assert_eq!(
        (
            samples[1].candle.close,
            samples[1].candle.volume,
            samples[1].closed
        ),
        (498_207, 354_195, false)
    );
    assert_eq!(samples[2].candle, samples[1].candle);
    assert!(samples[2].closed);
    assert_eq!(
        (
            samples[3].candle.open_time,
            samples[3].candle.volume,
            samples[3].closed
        ),
        (LAST, 2, false)
    );
    server.await.unwrap();
}
