//! The replay agent mode in-process, driven by an rmcp client over an in-memory pipe,
//! against a temp data folder, a wiremock Binance and a fixed clock. No test touches the
//! real network.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use rmcp::service::{RoleClient, RunningService};
use sandchart_core::{Anchor, Candle, Drawing, DrawingBody, InstrumentId, Style, format_scaled};
use sandchart_data::Binance;
use sandchart_engine::Engine;
use sandchart_mcp::{AGENT_TOOLS, ReplayAgent, Sandchart};
use serde_json::{Value, json};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const EXCHANGE_INFO: &str = include_str!("../../data/tests/fixtures/exchange_info.json");
const H: i64 = 3_600_000;
/// Open time of the first hourly candle the mock serves.
const T0: i64 = 1_700_000_000_000 / H * H;
/// Bars before the first replayed bar.
const CONTEXT: usize = 600;
/// Open time of the first replayed bar (bar 0).
const START: i64 = T0 + CONTEXT as i64 * H;

/// `n` hourly candles from `T0 + first * H`: a seeded random walk around 20000.00.
fn walk(first: usize, n: usize, seed: u64) -> Vec<Candle> {
    let mut x = seed;
    let mut rnd = move |m: i64| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((x >> 33) % m as u64) as i64
    };
    let mut close = 2_000_000;
    (first..first + n)
        .map(|i| {
            let open = close;
            close = (open + rnd(3_001) - 1_500).max(1_000_000);
            Candle {
                open_time: T0 + i as i64 * H,
                open,
                high: open.max(close) + rnd(800),
                low: open.min(close) - rnd(800),
                close,
                volume: 50_000 + rnd(450_000),
            }
        })
        .collect()
}

/// The history up to and including bar `last` (counted from `START`).
fn history(last: usize) -> Vec<Candle> {
    walk(0, CONTEXT + last + 1, 7)
}

/// The close time of bar `last` plus half a bar: the next bar is still forming.
fn now_after(last: usize) -> i64 {
    START + (last as i64 + 1) * H + H / 2
}

fn price(ticks: i64) -> String {
    format_scaled(ticks, 2)
}

fn kline_rows(candles: &[Candle]) -> String {
    let rows: Vec<Value> = candles
        .iter()
        .map(|c| {
            json!([
                c.open_time,
                price(c.open),
                price(c.high),
                price(c.low),
                price(c.close),
                format_scaled(c.volume, 5),
                c.open_time + H - 1,
                "0",
                1,
                "0",
                "0",
                "0"
            ])
        })
        .collect();
    Value::Array(rows).to_string()
}

fn json_body(body: String) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.into_bytes(), "application/json")
}

/// Every klines request gets the candles that open at or before its `endTime` (all when
/// there is none), at most `limit`, as Binance answers; the clock is not consulted.
struct Series(Vec<Candle>);

impl wiremock::Respond for Series {
    fn respond(&self, req: &wiremock::Request) -> ResponseTemplate {
        let q = |k: &str| {
            req.url
                .query_pairs()
                .find(|(n, _)| n == k)
                .and_then(|(_, v)| v.parse::<i64>().ok())
        };
        let end = q("endTime").unwrap_or(i64::MAX);
        let limit = q("limit").unwrap_or(500) as usize;
        let upto: Vec<Candle> = self
            .0
            .iter()
            .copied()
            .filter(|c| c.open_time <= end)
            .collect();
        json_body(kline_rows(&upto[upto.len().saturating_sub(limit)..]))
    }
}

fn pair() -> InstrumentId {
    InstrumentId {
        source: "binance".into(),
        symbol: "BTCUSDT".into(),
    }
}

struct Harness {
    client: RunningService<RoleClient, ()>,
    mock: MockServer,
    dir: tempfile::TempDir,
    engine: Arc<Engine>,
    clock: Arc<AtomicI64>,
}

/// The agent server over an exchange serving `candles`, with the clock at `now`, the
/// instrument list stored, and an hline and a trend line of the pair.
async fn harness(candles: Vec<Candle>, now: i64) -> Harness {
    let mock = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v3/exchangeInfo"))
        .respond_with(json_body(EXCHANGE_INFO.to_owned()))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v3/klines"))
        .respond_with(Series(candles))
        .mount(&mock)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(AtomicI64::new(now));
    let at = Arc::clone(&clock);
    let binance = Binance::new(
        Url::parse(&mock.uri()).unwrap(),
        Url::parse("ws://127.0.0.1:1").unwrap(),
    );
    let engine = Engine::open_secondary_with_clock(
        dir.path(),
        None,
        vec![Arc::new(binance)],
        Arc::new(move || at.load(Ordering::SeqCst)),
    )
    .unwrap();
    let engine = Arc::new(engine);
    engine.sync_instruments("binance").await.unwrap();
    let line = |id: &str, body| Drawing {
        id: id.into(),
        instrument: pair(),
        price_scale: 2,
        body,
        style: Style {
            color: 0,
            width: 1,
            dash: false,
        },
        locked: false,
        hidden: false,
        z: 0,
        updated_at: 0,
    };
    let level = history(40)[CONTEXT + 30].close;
    engine
        .save_drawing(line("hline-1", DrawingBody::Hline { p: level }))
        .await
        .unwrap();
    let trend = DrawingBody::Trend {
        a: Anchor {
            t: START - 100 * H,
            p: 1_900_000,
        },
        b: Anchor {
            t: START,
            p: 1_950_000,
        },
        extend_left: false,
        extend_right: true,
    };
    engine.save_drawing(line("trend-1", trend)).await.unwrap();
    let (server_io, client_io) = tokio::io::duplex(1 << 22);
    let server = ReplayAgent::new(Arc::clone(&engine));
    tokio::spawn(async move {
        let running = server.serve(server_io).await.unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    Harness {
        client,
        mock,
        dir,
        engine,
        clock,
    }
}

impl Harness {
    async fn result(&self, name: &str, args: Value) -> CallToolResult {
        let args = args.as_object().cloned().expect("arguments are an object");
        self.client
            .call_tool(CallToolRequestParams::new(name.to_owned()).with_arguments(args))
            .await
            .unwrap()
    }

    /// The answer as the agent reads it: whether it failed, and its text.
    async fn raw(&self, name: &str, args: Value) -> (bool, String) {
        let r = self.result(name, args).await;
        let text = r.content[0].as_text().expect("text content").text.clone();
        (r.is_error == Some(true), text)
    }

    async fn call(&self, name: &str, args: Value) -> Value {
        let (failed, text) = self.raw(name, args).await;
        assert!(!failed, "{name} failed: {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn fail(&self, name: &str, args: Value) -> String {
        let (failed, text) = self.raw(name, args).await;
        assert!(failed, "{name} did not fail: {text}");
        text
    }

    async fn begin(&self, anonymize: bool) -> Value {
        self.call(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START, "anonymize": anonymize }),
        )
        .await
    }
}

fn assert_contains(haystack: &str, needle: &str) {
    assert!(haystack.contains(needle), "{needle:?} not in {haystack:?}");
}

/// A level `permille` of the state's close, in the session's terms: an index string, or
/// ticks (then the call also needs `priceScale`).
fn level(state: &Value, permille: i64) -> Value {
    match &state["close"] {
        Value::String(s) => {
            let (int, frac) = s.split_once('.').unwrap();
            let units: i64 = format!("{int}{frac}").parse().unwrap();
            Value::String(format_scaled(units * permille / 1000, 4))
        }
        v => json!(v.as_i64().unwrap() * permille / 1000),
    }
}

/// Open-trade arguments with a stop and a take around the state's close.
fn open_args(state: &Value, side: &str, stop: i64, take: i64) -> Value {
    let mut a = json!({ "side": side, "stop": level(state, stop), "take": level(state, take) });
    if !state["close"].is_string() {
        a["priceScale"] = json!(2);
    }
    a
}

#[tokio::test]
async fn agent_mode_lists_only_session_tools() {
    let h = harness(history(40), now_after(40)).await;
    let info = h.client.peer_info().unwrap();
    let text = info.instructions.as_deref().unwrap();
    assert_contains(text, "100.0000");
    assert_contains(text, "in R");
    assert_contains(text, "not revealed yet");
    let mut tools: Vec<Tool> = h.client.list_all_tools().await.unwrap();
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    assert_eq!(names, AGENT_TOOLS);
    for t in &tools {
        let d = t.description.as_deref().unwrap_or_default();
        assert!(!d.is_empty() && d.len() < 300, "{}: {d:?}", t.name);
    }
    let schema = |name: &str| {
        let t = tools.iter().find(|t| t.name == name).unwrap();
        Value::Object((*t.input_schema).clone()).to_string()
    };
    assert_contains(&schema("replay_begin"), "allowShort");
    assert_contains(&schema("replay_step"), "until");
    assert_contains(&schema("replay_status"), "lastBars");
    let args = json!({ "symbol": "BTCUSDT", "timeframe": "1h" });
    let r = h
        .client
        .call_tool(
            CallToolRequestParams::new("get_candles")
                .with_arguments(args.as_object().cloned().unwrap()),
        )
        .await;
    let refused = match r {
        Err(e) => e.to_string(),
        Ok(r) => {
            assert_eq!(r.is_error, Some(true));
            r.content[0].as_text().unwrap().text.clone()
        }
    };
    assert_contains(&refused, "not found");
    let e = h
        .fail("replay_status", json!({ "lastBars": 5, "x": 1 }))
        .await;
    assert_contains(&e, "unknown field `x`");
}

#[tokio::test]
async fn begin_step_open_close_end_happy_path() {
    let candles = history(40);
    let h = harness(candles.clone(), now_after(40)).await;
    let begun = h.begin(false).await;
    let st = &begun["state"];
    assert_eq!(begun["instrument"]["symbol"], "BTCUSDT");
    assert_eq!(st["cut"], START + H);
    assert_eq!(st["close"], candles[CONTEXT].close);
    assert_eq!(st["closeDecimal"], price(candles[CONTEXT].close));
    assert_eq!(st["openTrade"], Value::Null);
    assert_eq!(st["caughtUp"], false);
    let id = begun["sessionId"].as_str().unwrap().to_owned();
    assert!(id.contains(&format!("-{:x}-", now_after(40))), "{id}");

    let stepped = h.call("replay_step", json!({ "bars": 2 })).await;
    assert_eq!(
        (stepped["stopped"].clone(), stepped["bars"].clone()),
        (json!("maxBars"), json!(2))
    );
    assert_eq!(stepped["newerError"], Value::Null);
    let st = stepped["state"].clone();
    assert_eq!(st["close"], candles[CONTEXT + 2].close);

    let opened = h
        .call("replay_open_trade", open_args(&st, "buy", 900, 1100))
        .await;
    let entry = candles[CONTEXT + 2].close;
    assert_eq!(opened["applied"]["stop"], entry * 900 / 1000);
    assert_eq!(opened["applied"]["takeDecimal"], price(entry * 1100 / 1000));
    let trade = &opened["state"]["openTrade"];
    assert_eq!(trade["side"], "long");
    assert_eq!(trade["entryPrice"], entry);
    assert_eq!(trade["reason"], "open");

    let edited = h
        .call(
            "replay_edit_trade",
            json!({ "stop": entry * 950 / 1000, "priceScale": 2 }),
        )
        .await;
    assert_eq!(edited["applied"]["stop"], entry * 950 / 1000);
    assert_eq!(edited["applied"]["take"], entry * 1100 / 1000);

    h.call("replay_step", json!({})).await;
    let closed = h.call("replay_close_trade", json!({})).await;
    assert_eq!(closed["state"]["openTrade"], Value::Null);
    assert_eq!(closed["state"]["closedTrades"], 1);
    let rows = h.engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].active);
    assert_eq!(rows[0].cut, START + 4 * H);
    assert_eq!(rows[0].commands.len(), 3);

    let ended = h.call("replay_end", json!({})).await;
    let trades = ended["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0]["reason"], "manual");
    assert_eq!(trades[0]["exitPrice"], candles[CONTEXT + 3].close);
    assert_eq!(ended["stats"]["count"], 1);
    let rows = h.engine.agent_sessions().await.unwrap();
    assert!(!rows[0].active);
    // The process is free for a new session.
    h.begin(true).await;
}

#[tokio::test]
async fn sell_is_refused_without_allow_short() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(true).await["state"].clone();
    let e = h
        .fail("replay_open_trade", open_args(&st, "sell", 1100, 900))
        .await;
    assert_eq!(
        e,
        "this session takes longs only; replay_begin with allowShort to allow shorts"
    );
    h.call("replay_end", json!({})).await;
    let begun = h
        .call(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START, "allowShort": true }),
        )
        .await;
    assert_eq!(begun["allowShort"], true);
    let opened = h
        .call(
            "replay_open_trade",
            open_args(&begun["state"], "sell", 1100, 900),
        )
        .await;
    assert_eq!(opened["state"]["openTrade"]["side"], "sell");
    let rows = h.engine.agent_sessions().await.unwrap();
    let row = rows.iter().find(|r| r.active).unwrap();
    assert!(row.allow_short && row.anonymize);
}

#[tokio::test]
async fn stop_above_entry_for_a_buy_is_refused() {
    let h = harness(history(40), now_after(40)).await;
    let begun = h.begin(true).await;
    assert_eq!(begun["state"]["close"], "100.0000");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "101", "take": "103.5" }),
        )
        .await;
    assert_eq!(
        e,
        "a buy needs its stop below the entry and its take above it: entry 100.0000 \
         (the last close), stop 101.0000, take 103.5000 as applied"
    );
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99.12345", "take": "103" }),
        )
        .await;
    assert_contains(&e, "at most 4 decimals");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": 1_900_000, "take": "103" }),
        )
        .await;
    assert_contains(&e, "must be an index value as a string");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99", "take": "103", "priceScale": 2 }),
        )
        .await;
    assert_contains(&e, "priceScale is not used in an anonymized session");
    // The stop rounds down to a tick, away from the entry; the answer states it.
    let ok = h
        .call(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99.0001", "take": "103" }),
        )
        .await;
    let stop = ok["applied"]["stop"].as_str().unwrap();
    assert!(stop <= "99.0001" && stop > "99.0000", "{stop}");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99", "take": "103" }),
        )
        .await;
    assert_eq!(
        e,
        "a trade is already open; replay_close_trade closes it first"
    );
    let e = h.fail("replay_edit_trade", json!({})).await;
    assert_eq!(e, "replay_edit_trade needs a stop, a take or both");
    let e = h.fail("replay_edit_trade", json!({ "take": "99.5" })).await;
    assert_contains(&e, "a buy needs its stop below the entry");
}

#[tokio::test]
async fn second_begin_is_refused() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(true).await;
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
        )
        .await;
    assert_eq!(
        e,
        "a replay session is already running; replay_end ends it first"
    );
}

#[tokio::test]
async fn step_before_begin_is_refused() {
    let h = harness(history(40), now_after(40)).await;
    for tool in AGENT_TOOLS.iter().filter(|t| **t != "replay_begin") {
        let args = match *tool {
            "replay_open_trade" => json!({ "side": "buy", "stop": "99", "take": "101" }),
            "replay_save" => json!({ "path": "/tmp/x.replay" }),
            _ => json!({}),
        };
        let e = h.fail(tool, args).await;
        assert_eq!(
            e, "no replay session is running; replay_begin starts one",
            "{tool}"
        );
    }
    // A start that is not a stored bar's open time is refused before any session exists.
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START + 1 }),
        )
        .await;
    assert_contains(&e, "no cached 1h bar opens at");
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "7h", "start": START }),
        )
        .await;
    assert_contains(&e, "unknown timeframe");
    let e = h.fail("replay_step", json!({})).await;
    assert_contains(&e, "no replay session is running");
}

#[tokio::test]
async fn a_span_longer_than_60_pages_is_refused_with_the_earliest_start_that_fits() {
    // 61 000 bars back from now; the replay asks for the first of them.
    let n = 61_000;
    let candles: Vec<Candle> = walk(0, n, 3);
    let now = T0 + n as i64 * H + H / 2;
    let h = harness(candles, now).await;
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": T0 }),
        )
        .await;
    let oldest = T0 + (n as i64 - 60_000) * H;
    assert_eq!(
        e,
        format!(
            "a replay stores at most 60000 1h bars from its start to now; the earliest \
             start that fits is {oldest}"
        )
    );
}

#[tokio::test]
async fn save_writes_a_file_run_replay_reads_with_equal_stats() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(true).await["state"].clone();
    h.call("replay_open_trade", open_args(&st, "buy", 995, 1003))
        .await;
    h.call("replay_step", json!({ "bars": 30 })).await;
    let st = h.call("replay_status", json!({ "lastBars": 1 })).await["state"].clone();
    if st["openTrade"].is_object() {
        h.call("replay_close_trade", json!({})).await;
    }
    let path = h.dir.path().join("agent.replay");
    let saved = h
        .call("replay_save", json!({ "path": path.to_str().unwrap() }))
        .await;
    let bytes = std::fs::metadata(&path).unwrap().len();
    assert_eq!(saved["bytes"], bytes);
    assert_eq!(saved["path"], path.to_str().unwrap());
    // Saving does not end the session.
    h.call("replay_step", json!({})).await;
    let ended = h.call("replay_end", json!({})).await;

    // The full server reads the file again with the same results.
    let other = tempfile::tempdir().unwrap();
    let engine = Engine::open_secondary(other.path(), None, vec![]).unwrap();
    let (server_io, client_io) = tokio::io::duplex(1 << 20);
    tokio::spawn(async move {
        let running = Sandchart::new(Arc::new(engine))
            .serve(server_io)
            .await
            .unwrap();
        let _ = running.waiting().await;
    });
    let client = ().serve(client_io).await.unwrap();
    let args = json!({ "path": path.to_str().unwrap() });
    let r = client
        .call_tool(
            CallToolRequestParams::new("run_replay")
                .with_arguments(args.as_object().cloned().unwrap()),
        )
        .await
        .unwrap();
    let got = r.structured_content.unwrap();
    assert_eq!(got["stats"], ended["stats"]);
    assert_eq!(got["stats"]["count"], 1);
    assert_eq!(got["trades"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn save_refuses_relative_paths_and_overwrite() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(true).await;
    let e = h
        .fail("replay_save", json!({ "path": "agent.replay" }))
        .await;
    assert_eq!(e, "\"agent.replay\" is not an absolute path");
    let txt = h.dir.path().join("agent.txt");
    let e = h.fail("replay_save", json!({ "path": txt })).await;
    assert_contains(&e, "is not a .replay file");
    let nowhere = h.dir.path().join("missing").join("agent.replay");
    let e = h.fail("replay_save", json!({ "path": nowhere })).await;
    assert_contains(&e, "does not exist");
    let there = h.dir.path().join("agent.replay");
    std::fs::write(&there, "mine").unwrap();
    let e = h.fail("replay_save", json!({ "path": there })).await;
    assert_contains(&e, "already exists; name a new file");
    assert_eq!(std::fs::read_to_string(&there).unwrap(), "mine");
}

/// Every string of `v`, with the integers.
fn leaves(v: &Value, strings: &mut Vec<String>, ints: &mut Vec<i64>) {
    match v {
        Value::String(s) => strings.push(s.clone()),
        Value::Number(n) => ints.extend(n.as_i64()),
        Value::Array(a) => a.iter().for_each(|x| leaves(x, strings, ints)),
        Value::Object(o) => {
            for (k, x) in o {
                strings.push(k.clone());
                leaves(x, strings, ints);
            }
        }
        _ => {}
    }
}

/// Fails when `text` (an answer or an error) shows the pair, a time, a date or a real
/// price of `candles`.
fn assert_hidden(text: &str, candles: &[Candle]) {
    let v: Value = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into()));
    let (mut strings, mut ints) = (Vec::new(), Vec::new());
    leaves(&v, &mut strings, &mut ints);
    let ticks: std::collections::HashSet<i64> = candles
        .iter()
        .flat_map(|c| [c.open, c.high, c.low, c.close])
        .collect();
    let decimals: Vec<String> = ticks.iter().map(|&t| price(t)).collect();
    for i in &ints {
        assert!(i.abs() < 1_000_000_000, "a time in {text}");
        assert!(!ticks.contains(i), "a tick {i} in {text}");
    }
    for s in &strings {
        let low = s.to_ascii_lowercase();
        for name in ["btc", "usdt", "binance"] {
            assert!(!low.contains(name), "{name} in {text}");
        }
        let b = s.as_bytes();
        let mut run = 0;
        for (i, c) in b.iter().enumerate() {
            run = if c.is_ascii_digit() { run + 1 } else { 0 };
            assert!(run < 10, "a time in {s:?}");
            // An ISO date: dddd-dd-dd.
            if i + 10 <= b.len() {
                let w = &b[i..i + 10];
                let d = |r: std::ops::Range<usize>| w[r].iter().all(u8::is_ascii_digit);
                assert!(
                    !(d(0..4) && w[4] == b'-' && d(5..7) && w[7] == b'-' && d(8..10)),
                    "a date in {s:?}"
                );
            }
        }
        for p in &decimals {
            assert!(!s.contains(p.as_str()), "the price {p} in {s:?}");
        }
    }
}

#[tokio::test]
async fn anonymized_answers_hide_symbol_times_and_prices() {
    let candles = history(80);
    let h = harness(candles.clone(), now_after(80)).await;
    let mut answers = Vec::new();
    let begun = h.raw(
        "replay_begin",
        json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
    );
    let (_, text) = begun.await;
    let begun: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(begun["sessionId"], Value::Null, "the id holds the clock");
    let st = begun["state"].clone();
    answers.push(text);
    let indicators = json!([
        { "module": "builtin.ema", "params": { "period": 5 } },
        { "module": "builtin.rsi" },
        { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } },
        { "module": "builtin.bollinger" }
    ]);
    let calls = [
        (
            "replay_status",
            json!({ "lastBars": 50, "indicators": indicators }),
        ),
        ("replay_step", json!({ "bars": 3 })),
        ("replay_open_trade", open_args(&st, "buy", 990, 1010)),
        ("replay_open_trade", open_args(&st, "buy", 990, 1010)),
        ("replay_edit_trade", json!({ "take": "250" })),
        ("replay_edit_trade", json!({ "stop": "200" })),
        ("replay_step", json!({ "bars": 40 })),
        ("replay_close_trade", json!({})),
        ("replay_edit_trade", json!({ "stop": "90" })),
        (
            "replay_step",
            json!({ "bars": 5, "until": { "touch": { "drawing": "hline-1" } } }),
        ),
        (
            "replay_step",
            json!({ "bars": 5, "until": { "touch": { "drawing": "nope" } } }),
        ),
        (
            "replay_step",
            json!({ "bars": 9, "until": { "marker": { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } } } }),
        ),
        ("replay_open_trade", open_args(&st, "sell", 1010, 990)),
        (
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        ),
        ("replay_step", json!({ "bars": 6000 })),
        ("replay_step", json!({ "bars": 5000 })),
        (
            "replay_status",
            json!({ "lastBars": 20, "indicators": indicators }),
        ),
        ("replay_step", json!({})),
        ("replay_end", json!({})),
    ];
    for (name, args) in calls {
        answers.push(h.raw(name, args).await.1);
    }
    assert_eq!(answers.len(), 20);
    for a in &answers {
        assert_hidden(a, &candles);
    }
    let all = answers.join("\n");
    // The session did reach the end and the indicator values are index prices.
    assert_contains(&all, "\"stopped\":\"caughtUp\"");
    assert_contains(&all, "\"kind\":\"hline\"");
    assert_contains(&all, "\"bar\":\"bar ");
}

#[tokio::test]
async fn engine_error_is_anonymized() {
    let candles = history(5);
    let h = harness(candles.clone(), now_after(5)).await;
    h.begin(true).await;
    // The simulation refuses a close without a trade; its message names a command number.
    let e = h.fail("replay_close_trade", json!({})).await;
    assert_eq!(e, "no trade is open; replay_open_trade opens one");
    // Newer bars fail to load: the exchange's message names the pair and times.
    Mock::given(method("GET"))
        .and(path("/api/v3/klines"))
        .respond_with(ResponseTemplate::new(500).set_body_string("BTCUSDT down at 1700000000000"))
        .with_priority(1)
        .mount(&h.mock)
        .await;
    h.clock.fetch_add(3 * H, Ordering::SeqCst);
    let stepped = h.call("replay_step", json!({ "bars": 10 })).await;
    assert_eq!(stepped["stopped"], "atEnd");
    assert_eq!(stepped["bars"], 5);
    assert_eq!(
        stepped["newerError"],
        "newer bars could not be loaded; the next replay_step tries again"
    );
    assert_hidden(&stepped.to_string(), &candles);
    // The same session without anonymization says what failed.
    h.call("replay_end", json!({})).await;
    h.clock.fetch_sub(3 * H, Ordering::SeqCst);
    h.begin(false).await;
    h.clock.fetch_add(3 * H, Ordering::SeqCst);
    let stepped = h.call("replay_step", json!({ "bars": 10 })).await;
    assert_contains(
        stepped["newerError"].as_str().unwrap(),
        "could not be loaded",
    );
}

/// Last bar the leak script reaches.
const LAST: usize = 150;

/// A scripted session of about 40 calls covering every tool except `replay_save`; returns
/// each answer as the agent reads it.
async fn script(h: &Harness, anonymize: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut say = |r: (bool, String)| {
        let v = serde_json::from_str::<Value>(&r.1).unwrap_or(Value::Null);
        out.push(format!("{}:{}", r.0, r.1));
        v
    };
    let indicators = json!([
        { "module": "builtin.ema", "params": { "period": 9 } },
        { "module": "builtin.rsi" },
        { "module": "builtin.macd" },
        { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } },
        { "module": "builtin.bollinger" }
    ]);
    let marker = json!({ "marker": { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 }, "shapes": ["up"] } });
    let begin =
        json!({ "symbol": "BTCUSDT", "base": "1h", "start": START, "anonymize": anonymize });
    let st = say(h.raw("replay_begin", begin.clone()).await)["state"].clone();
    say(h.raw("replay_begin", begin).await);
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        )
        .await);
    say(h.raw("replay_step", json!({})).await);
    say(h.raw("replay_status", json!({ "lastBars": 3 })).await);
    let st2 = say(h.raw("replay_step", json!({ "bars": 3 })).await)["state"].clone();
    say(h
        .raw("replay_open_trade", open_args(&st2, "sell", 1010, 990))
        .await);
    say(h
        .raw("replay_open_trade", open_args(&st2, "buy", 1010, 1020))
        .await);
    say(h
        .raw("replay_open_trade", open_args(&st2, "buy", 992, 1015))
        .await);
    say(h.raw("replay_status", json!({ "lastBars": 5 })).await);
    say(h
        .raw("replay_open_trade", open_args(&st2, "buy", 992, 1015))
        .await);
    say(h.raw("replay_edit_trade", json!({})).await);
    let edit = match &st["close"] {
        Value::String(_) => json!({ "take": level(&st2, 1030) }),
        _ => json!({ "take": level(&st2, 1030), "priceScale": 2 }),
    };
    say(h.raw("replay_edit_trade", edit).await);
    say(h.raw("replay_step", json!({ "bars": 60 })).await);
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 30, "indicators": indicators }),
        )
        .await);
    say(h.raw("replay_close_trade", json!({})).await);
    say(h
        .raw(
            "replay_step",
            json!({ "bars": 8, "until": { "touch": { "drawing": "hline-1" } } }),
        )
        .await);
    say(h
        .raw(
            "replay_step",
            json!({ "bars": 8, "until": { "touch": { "drawing": "trend-1" } } }),
        )
        .await);
    say(h
        .raw(
            "replay_step",
            json!({ "until": { "touch": { "drawing": "missing" } } }),
        )
        .await);
    for _ in 0..3 {
        say(h
            .raw("replay_step", json!({ "bars": 12, "until": marker }))
            .await);
    }
    let st3 = say(h.raw("replay_status", json!({ "lastBars": 1 })).await)["state"].clone();
    say(h
        .raw("replay_open_trade", open_args(&st3, "buy", 985, 1030))
        .await);
    say(h.raw("replay_step", json!({ "bars": 2 })).await);
    say(h.raw("replay_status", json!({ "lastBars": 10, "indicators": [{ "module": "builtin.sma", "params": { "period": 3 } }] })).await);
    say(h.raw("replay_close_trade", json!({})).await);
    say(h.raw("replay_close_trade", json!({})).await);
    say(h.raw("replay_step", json!({ "bars": 0 })).await);
    say(h.raw("replay_status", json!({ "lastBars": 201 })).await);
    say(h.raw("replay_status", json!({ "indicators": [indicators[0], indicators[1], indicators[2], indicators[3], indicators[4], indicators[0]] })).await);
    say(h
        .raw(
            "replay_status",
            json!({ "indicators": [{ "module": "builtin.nope" }] }),
        )
        .await);
    let st4 = say(h.raw("replay_status", json!({ "lastBars": 1 })).await)["state"].clone();
    say(h
        .raw("replay_open_trade", open_args(&st4, "buy", 900, 1500))
        .await);
    // To the last bar: the exchange has nothing closed after it at this clock.
    let mut stopped = String::new();
    for _ in 0..6 {
        if stopped == "caughtUp" {
            break;
        }
        let v = say(h.raw("replay_step", json!({ "bars": 5000 })).await);
        stopped = v["stopped"].as_str().unwrap_or_default().to_owned();
    }
    assert_eq!(stopped, "caughtUp", "the script reaches the last bar");
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        )
        .await);
    say(h.raw("replay_step", json!({})).await);
    say(h.raw("replay_close_trade", json!({})).await);
    say(h.raw("replay_end", json!({})).await);
    say(h.raw("replay_end", json!({})).await);
    out
}

/// The acceptance test of ADR 0009: one scripted session over two exchanges that are
/// equal up to the last cut the script reaches and differ after it (one ends there, one
/// has 1000 more random bars, which the cache then holds) gives byte-for-byte the same
/// answers, anonymized or not.
#[tokio::test]
async fn no_answer_depends_on_bars_after_the_cut() {
    let ends = history(LAST);
    let mut more = ends.clone();
    more.extend(walk(CONTEXT + LAST + 1, 1000, 99));
    let now = now_after(LAST);
    for anonymize in [true, false] {
        let a = harness(ends.clone(), now).await;
        let first = script(&a, anonymize).await;
        let b = harness(more.clone(), now).await;
        let second = script(&b, anonymize).await;
        assert!(first.len() >= 40, "{} calls", first.len());
        // The longer exchange's bars after the cut did reach the cache.
        let stored = b
            .engine
            .load_chart(&pair(), sandchart_core::Timeframe::H1, None)
            .await
            .unwrap();
        assert!(stored.candles.last().unwrap().open_time > START + LAST as i64 * H);
        for (i, (x, y)) in first.iter().zip(&second).enumerate() {
            assert_eq!(x, y, "answer {i} differs (anonymize {anonymize})");
        }
        assert_eq!(first.len(), second.len());
        let all = first.join("\n");
        assert_contains(&all, "\"stopped\":\"candidate\"");
        assert_contains(&all, "\"stopped\":\"caughtUp\"");
        assert_contains(&all, "\"levels\":[{");
    }
}
