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
use sandchart_mcp::{AGENT_TOOLS, PRESET_ONLY, Preset, ReplayAgent, Sandchart};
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

/// `n` hourly candles from `T0 + first * H`: a seeded random walk around 61443.01 with
/// volumes of 500 to 5000.
fn walk(first: usize, n: usize, seed: u64) -> Vec<Candle> {
    let mut x = seed;
    let mut rnd = move |m: i64| {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((x >> 33) % m as u64) as i64
    };
    let mut close = 6_144_301;
    (first..first + n)
        .map(|i| {
            let open = close;
            close = (open + rnd(40_001) - 20_000).max(1_000_000);
            Candle {
                open_time: T0 + i as i64 * H,
                open,
                high: open.max(close) + rnd(8_000),
                low: open.min(close) - rnd(8_000),
                close,
                volume: 50_000_000 + rnd(450_000_000),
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

/// A line drawing of the pair at price scale 2.
fn line(id: &str, body: DrawingBody) -> Drawing {
    Drawing {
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
    }
}

struct Harness {
    client: RunningService<RoleClient, ()>,
    mock: MockServer,
    dir: tempfile::TempDir,
    engine: Arc<Engine>,
    clock: Arc<AtomicI64>,
    /// The server, as `main` keeps it to end the session after the client is gone.
    agent: ReplayAgent,
}

/// The agent server over an exchange serving `candles`, with the clock at `now`, the
/// instrument list stored, and an hline and a trend line of the pair.
async fn harness(candles: Vec<Candle>, now: i64) -> Harness {
    preset_harness(candles, now, None).await
}

/// [`harness`] with a session preset by the owner.
async fn preset_harness(candles: Vec<Candle>, now: i64, preset: Option<Preset>) -> Harness {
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
    let level = history(40)[CONTEXT + 30].close;
    engine
        .save_drawing(line("hline-1", DrawingBody::Hline { p: level }))
        .await
        .unwrap();
    let trend = DrawingBody::Trend {
        a: Anchor {
            t: START - 100 * H,
            p: 6_000_000,
        },
        b: Anchor {
            t: START,
            p: 6_050_000,
        },
        extend_left: false,
        extend_right: true,
        log: false,
    };
    engine.save_drawing(line("trend-1", trend)).await.unwrap();
    // Drawn on a bar after the start: listed only once the cut has passed it.
    let late = DrawingBody::Trend {
        a: Anchor {
            t: START - 10 * H,
            p: 6_100_000,
        },
        b: Anchor {
            t: START + 50 * H,
            p: 6_200_000,
        },
        extend_left: false,
        extend_right: true,
        log: false,
    };
    engine.save_drawing(line("trend-late", late)).await.unwrap();
    let hray = DrawingBody::Hray {
        a: Anchor {
            t: START - 20 * H,
            p: 6_020_000,
        },
    };
    engine.save_drawing(line("hray-1", hray)).await.unwrap();
    let channel = |c_t: i64| DrawingBody::Channel {
        a: Anchor {
            t: START - 100 * H,
            p: 6_000_000,
        },
        b: Anchor {
            t: START - 50 * H,
            p: 6_000_000,
        },
        c: Anchor {
            t: c_t,
            p: 6_100_000,
        },
        extend_left: false,
        extend_right: true,
        mid: true,
        log: false,
    };
    engine
        .save_drawing(line("channel-1", channel(START - 80 * H)))
        .await
        .unwrap();
    // Its base is before the start, but its third point is on bar 50.
    engine
        .save_drawing(line("channel-late", channel(START + 50 * H)))
        .await
        .unwrap();
    let (server_io, client_io) = tokio::io::duplex(1 << 22);
    let server = ReplayAgent::with_preset(Arc::clone(&engine), preset);
    let agent = server.clone();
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
        agent,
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
    assert_eq!(AGENT_TOOLS.len(), 14);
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
    assert_eq!(trade["side"], "buy", "the side is said as on input");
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

/// A client that goes away without replay_end (a budget cap, a crash) leaves no active
/// row: the server ends the session when the connection closes.
#[tokio::test]
async fn a_session_ends_when_its_client_disconnects() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(true).await;
    h.call("replay_step", json!({ "bars": 3 })).await;
    assert!(h.engine.agent_sessions().await.unwrap()[0].active);
    let Harness {
        client,
        engine,
        agent,
        ..
    } = h;
    client.cancel().await.unwrap();
    agent.shutdown().await.unwrap();
    let rows = engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].active);
    assert!(
        engine
            .replay_state(sandchart_core::Timeframe::H1, 0, 0)
            .is_err()
    );
    // Nothing open: a second call does nothing.
    agent.shutdown().await.unwrap();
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

/// On a coarse grid a level can round onto the entry tick itself; the refusal states the
/// levels as applied, so the agent sees why.
#[tokio::test]
async fn a_level_that_rounds_onto_the_entry_is_refused_with_the_applied_values() {
    let candles = divided(history(40), 122_886);
    // A price of 0.50: one tick is 2.0000 in index terms.
    assert_eq!(candles[CONTEXT].close, 50);
    let h = harness(candles, now_after(40)).await;
    h.begin(true).await;
    // The take 100.9 is 50.45 ticks, the nearest is 50, the entry; the stop 99.5 is 49.75
    // ticks, rounded down to 49, which is 98.0000.
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99.5", "take": "100.9" }),
        )
        .await;
    assert_eq!(
        e,
        "a buy needs its stop below the entry and its take above it: entry 100.0000 \
         (the last close), stop 98.0000, take 100.0000 as applied"
    );
}

/// `until.marker` of an anonymized session runs the module on the index bars the status
/// shows, so a candidate stop is always on a bar the status marks. Bar 5's low is one tick
/// under the lows before it: a sweep in real prices, the same index value in index prices.
#[tokio::test]
async fn a_marker_stop_is_on_a_bar_the_status_marks() {
    let flat = |i: usize, low: i64| Candle {
        open_time: T0 + i as i64 * H,
        open: 6_144_401,
        high: 6_144_501,
        low,
        close: 6_144_401,
        volume: 100_000_000,
    };
    let candles: Vec<Candle> = (0..CONTEXT + 41)
        .map(|i| {
            flat(
                i,
                if i == CONTEXT + 5 {
                    6_144_300
                } else {
                    6_144_301
                },
            )
        })
        .collect();
    let until = json!({ "bars": 20, "until": { "marker": {
        "module": "builtin.setups", "params": { "lookback": 3, "pullback": false } } } });
    let setups = json!({ "lastBars": 30, "indicators": [
        { "module": "builtin.setups", "params": { "lookback": 3, "pullback": false } }] });
    for anonymize in [false, true] {
        let h = harness(candles.clone(), now_after(40)).await;
        h.begin(anonymize).await;
        let stepped = h.call("replay_step", until.clone()).await;
        let status = h.call("replay_status", setups.clone()).await;
        let marks = &status["indicators"][0]["series"][0]["markers"];
        let marked: Vec<&Value> = marks
            .as_array()
            .unwrap()
            .iter()
            .map(|m| &m["bar"])
            .collect();
        match anonymize {
            false => {
                assert_eq!(stepped["stopped"], "candidate");
                assert_eq!(stepped["bars"], 5);
                assert_eq!(marked, [&json!(START + 5 * H)]);
            }
            true => {
                assert_eq!(stepped["stopped"], "maxBars", "{stepped}");
                assert!(marked.is_empty(), "{marks}");
            }
        }
    }
}

/// `ind` of every bar in `status`, by key and series, oldest first.
fn ind(status: &Value, key: &str, series: &str) -> Vec<Value> {
    status["bars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["ind"][key][series].clone())
        .collect()
}

#[tokio::test]
async fn status_puts_indicator_values_on_their_bars() {
    let h = harness(history(80), now_after(80)).await;
    h.begin(false).await;
    h.call("replay_step", json!({ "bars": 40 })).await;
    let indicators = json!([
        { "module": "builtin.ema", "params": { "period": 5 } },
        { "module": "builtin.ema", "params": { "period": 10 } },
        { "module": "builtin.bollinger" },
        { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } }
    ]);
    let five = h
        .call(
            "replay_status",
            json!({ "lastBars": 5, "indicators": indicators }),
        )
        .await;
    let three = h
        .call(
            "replay_status",
            json!({ "lastBars": 3, "indicators": indicators }),
        )
        .await;
    assert!(!five.to_string().contains("\"values\""), "{five}");
    let bar = &five["bars"][4];
    let keys: Vec<&String> = bar["ind"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["builtin.bollinger", "builtin.ema", "builtin.ema#2"]);
    for series in ["basis", "upper", "lower"] {
        assert!(bar["ind"]["builtin.bollinger"][series].is_f64(), "{series}");
    }
    // The band between upper and lower has no values of its own.
    assert!(bar["ind"]["builtin.bollinger"].get("fill").is_none());
    assert_ne!(
        bar["ind"]["builtin.ema"]["ema"],
        bar["ind"]["builtin.ema#2"]["ema"]
    );
    // The same bar has the same values whatever the window.
    for (key, series) in [
        ("builtin.ema", "ema"),
        ("builtin.ema#2", "ema"),
        ("builtin.bollinger", "upper"),
    ] {
        assert_eq!(
            ind(&five, key, series)[2..],
            ind(&three, key, series)[..],
            "{key}"
        );
    }
    assert_eq!(five["bars"][2]["label"], three["bars"][0]["label"]);
    // Markers stay with their module, labelled by bar.
    let setups = &five["indicators"][3];
    assert_eq!(setups["module"], "builtin.setups");
    assert!(setups["series"][0]["markers"].is_array(), "{setups}");
    assert_eq!(five["indicators"][0]["series"], json!([]));
}

#[tokio::test]
async fn a_candidate_stop_says_what_fired() {
    let flat = |i: usize, low: i64| Candle {
        open_time: T0 + i as i64 * H,
        open: 6_144_401,
        high: 6_144_501,
        low,
        close: 6_144_401,
        volume: 100_000_000,
    };
    // Bar 5 sweeps the lows before it, also in index terms.
    let candles: Vec<Candle> = (0..CONTEXT + 41)
        .map(|i| {
            flat(
                i,
                if i == CONTEXT + 5 {
                    6_100_000
                } else {
                    6_144_301
                },
            )
        })
        .collect();
    let until = json!({ "bars": 20, "until": { "marker": {
        "module": "builtin.setups", "params": { "lookback": 3, "pullback": false } } } });
    for anonymize in [false, true] {
        let h = harness(candles.clone(), now_after(40)).await;
        h.begin(anonymize).await;
        let stepped = h.call("replay_step", until.clone()).await;
        assert_eq!(stepped["stopped"], "candidate");
        let bar = match anonymize {
            false => json!(START + 5 * H),
            true => json!("bar 5, Sun 03:00 UTC"),
        };
        assert_eq!(
            stepped["candidate"],
            json!({ "bar": bar, "markers": [{ "shape": "up", "text": "SW" }] })
        );
        let next = h.call("replay_step", json!({ "bars": 2 })).await;
        assert_eq!(next["stopped"], "maxBars");
        assert!(next.get("candidate").is_none(), "{next}");
    }
    // A touch names the drawing and its level at the bar.
    let candles = history(40);
    let hline = candles[CONTEXT + 30].close;
    for anonymize in [false, true] {
        let h = harness(candles.clone(), now_after(40)).await;
        h.begin(anonymize).await;
        let until = json!({ "bars": 40, "until": { "touch": { "drawing": "hline-1" } } });
        let stepped = h.call("replay_step", until).await;
        assert_eq!(stepped["stopped"], "candidate", "{stepped}");
        let c = &stepped["candidate"];
        assert_eq!(c["drawing"], "hline-1");
        // The bar that closes at the cut: its label, or its open time.
        let cut = &stepped["state"]["cut"];
        let bar = match anonymize {
            true => cut.clone(),
            false => json!(cut.as_i64().unwrap() - H),
        };
        assert_eq!(c["bar"], bar);
        match anonymize {
            false => {
                assert_eq!(c["level"], hline);
                assert_eq!(c["levelDecimal"], price(hline));
            }
            true => assert!(
                c["level"].is_string() && c.get("levelDecimal").is_none(),
                "{c}"
            ),
        }
    }
}

#[tokio::test]
async fn new_only_shows_the_bars_since_the_last_status() {
    let h = harness(history(80), now_after(80)).await;
    h.begin(false).await;
    let first = h
        .call("replay_status", json!({ "newOnly": true, "lastBars": 4 }))
        .await;
    assert_eq!(
        first["bars"].as_array().unwrap().len(),
        4,
        "the first call is a plain one"
    );
    h.call("replay_step", json!({ "bars": 3 })).await;
    let new = h
        .call(
            "replay_status",
            json!({ "newOnly": true, "indicators": [{ "module": "builtin.ema", "params": { "period": 5 } }] }),
        )
        .await;
    let labels: Vec<Value> = new["bars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["label"].clone())
        .collect();
    let opens: Vec<i64> = (1..=3).map(|i| START + i * H).collect();
    let want: Vec<Value> = opens.iter().map(|&t| json!(iso(t))).collect();
    assert_eq!(labels, want);
    assert!(new.get("omittedBars").is_none(), "{new}");
    assert!(new["bars"][2]["ind"]["builtin.ema"]["ema"].is_f64());
    let none = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(none["bars"], json!([]));
    h.call("replay_step", json!({ "bars": 50 })).await;
    let capped = h
        .call("replay_status", json!({ "newOnly": true, "lastBars": 10 }))
        .await;
    assert_eq!(capped["bars"].as_array().unwrap().len(), 10);
    assert_eq!(capped["omittedBars"], 40);
    assert_eq!(capped["bars"][9]["label"], json!(iso(START + 53 * H)));
    // A plain status counts as a look too.
    h.call("replay_step", json!({ "bars": 2 })).await;
    h.call("replay_status", json!({ "lastBars": 1 })).await;
    let none = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(none["bars"], json!([]));
    // A new session starts with no last look.
    h.call("replay_end", json!({})).await;
    h.begin(false).await;
    let fresh = h
        .call("replay_status", json!({ "newOnly": true, "lastBars": 5 }))
        .await;
    assert_eq!(fresh["bars"].as_array().unwrap().len(), 5);
}

/// `2026-06-01T08:00Z` for a time in milliseconds, as the plain bar summary labels it.
fn iso(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let min = ms.rem_euclid(86_400_000) / 60_000;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}Z", min / 60, min % 60)
}

#[tokio::test]
async fn status_lists_the_closed_trades_as_replay_end_does() {
    let h = harness(history(80), now_after(80)).await;
    let st = h.begin(true).await["state"].clone();
    for _ in 0..21 {
        h.call(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "50", "take": "200" }),
        )
        .await;
        h.call("replay_step", json!({})).await;
        h.call("replay_close_trade", json!({})).await;
    }
    h.call("replay_open_trade", open_args(&st, "buy", 500, 2000))
        .await;
    let status = h.call("replay_status", json!({ "lastBars": 1 })).await;
    let trades = status["trades"].as_array().unwrap();
    assert_eq!(trades.len(), 20, "the last 20");
    assert_eq!(status["state"]["closedTrades"], 21);
    assert!(status["state"]["openTrade"].is_object());
    let ended = h.call("replay_end", json!({})).await;
    let all = ended["trades"].as_array().unwrap();
    assert_eq!(all.len(), 22, "replay_end has the open one too");
    assert_eq!(trades[..], all[1..21]);
    assert_eq!(trades[19]["side"], "buy");
    assert_eq!(trades[19]["reason"], "manual");
    assert!(trades[19]["entryPrice"].is_string(), "{}", trades[19]);
}

#[tokio::test]
async fn open_trade_describes_the_fills() {
    let h = harness(history(5), now_after(5)).await;
    let tools = h.client.list_all_tools().await.unwrap();
    let open = tools
        .iter()
        .find(|t| t.name == "replay_open_trade")
        .unwrap();
    let text = open.description.clone().unwrap();
    for fact in [
        "close of the last revealed bar",
        "at the bar's open when the bar opens beyond it",
        "counts as the stop",
    ] {
        assert_contains(&text, fact);
    }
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
    // The list of indicators needs no session.
    h.call("replay_indicators", json!({})).await;
    let needs = |t: &&&str| !["replay_begin", "replay_indicators"].contains(*t);
    for tool in AGENT_TOOLS.iter().filter(needs) {
        let args = match *tool {
            "replay_open_trade" => json!({ "side": "buy", "stop": "99", "take": "101" }),
            "replay_save" => json!({ "path": "/tmp/x.replay" }),
            "replay_draw" => json!({ "kind": "level", "price": "99" }),
            "replay_erase" | "replay_indicator_off" => json!({ "id": "d1" }),
            "replay_note" => json!({ "text": "waiting" }),
            "replay_indicator_on" => json!({ "module": "builtin.ema" }),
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
    // The file's size hints at the price magnitude: an anonymized answer leaves it out.
    assert_eq!(saved, json!({ "path": path.to_str().unwrap() }));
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

    // A plain session's answer has the size.
    h.begin(false).await;
    let plain = h.dir.path().join("plain.replay");
    let saved = h
        .call("replay_save", json!({ "path": plain.to_str().unwrap() }))
        .await;
    assert_eq!(saved["bytes"], std::fs::metadata(&plain).unwrap().len());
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
        Value::Number(n) => {
            ints.extend(n.as_i64());
            // A time sent as a float still is a time.
            if let Some(f) = n.as_f64().filter(|f| f.abs() >= 1e9) {
                ints.push(f as i64);
            }
        }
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
        // A Unix time in seconds or milliseconds, such as the session's start.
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
        { "module": "builtin.macd" }
    ]);
    let added = json!([
        { "module": "builtin.vwap" },
        { "module": "builtin.atr" },
        { "module": "builtin.stoch" },
        { "module": "builtin.volume_ma" }
    ]);
    let saved = h.dir.path().join("anon.replay");
    let saved = saved.to_str().unwrap();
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
        (
            "replay_status",
            json!({ "newOnly": true, "lastBars": 10, "indicators": indicators }),
        ),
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
        (
            "replay_status",
            json!({ "lastBars": 200, "indicators": added }),
        ),
        ("replay_status", json!({ "newOnly": true })),
        ("replay_step", json!({ "bars": 6000 })),
        ("replay_step", json!({ "bars": 5000 })),
        (
            "replay_status",
            json!({ "lastBars": 20, "indicators": indicators }),
        ),
        ("replay_step", json!({})),
        ("replay_save", json!({ "path": saved })),
        ("replay_end", json!({})),
    ];
    // The marks of a second session: drawn, listed and shown.
    let marks = [
        (
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
        ),
        ("replay_step", json!({ "bars": 4 })),
        (
            "replay_draw",
            json!({ "kind": "level", "price": "99", "label": "floor" }),
        ),
        (
            "replay_draw",
            json!({ "kind": "trend", "from": { "bar": 1, "price": "99" }, "to": { "bar": 4, "price": "101" } }),
        ),
        (
            "replay_draw",
            json!({ "kind": "zone", "from": { "bar": -5, "price": "98" }, "to": { "bar": 2, "price": "102" } }),
        ),
        (
            "replay_draw",
            json!({ "kind": "zone", "from": { "bar": -5, "price": "98" }, "to": { "bar": 9, "price": "102" } }),
        ),
        ("replay_draw", json!({ "kind": "level", "price": "100001" })),
        ("replay_erase", json!({ "id": "d2" })),
        ("replay_erase", json!({ "id": "d9" })),
        ("replay_note", json!({ "text": "a floor under the range" })),
        ("replay_note", json!({ "text": "" })),
        ("replay_indicators", json!({})),
        ("replay_indicator_on", json!({ "module": "builtin.macd" })),
        (
            "replay_indicator_on",
            json!({ "module": "builtin.ema", "params": { "period": 0 } }),
        ),
        (
            "replay_status",
            json!({ "lastBars": 20, "indicators": indicators }),
        ),
        (
            "replay_step",
            json!({ "bars": 20, "until": { "touch": { "drawing": "d1" } } }),
        ),
        ("replay_indicator_off", json!({ "id": "i1" })),
        ("replay_status", json!({ "newOnly": true })),
        (
            "replay_status",
            json!({ "timeframe": "4h", "lastBars": 50, "indicators": indicators }),
        ),
        (
            "replay_status",
            json!({ "timeframe": "1d", "indicators": indicators }),
        ),
        ("replay_status", json!({ "timeframe": "30m" })),
    ];
    let mut mark_answers = Vec::new();
    for (name, args) in marks {
        mark_answers.push(without_labels(&h.raw(name, args).await.1));
    }
    for a in &mark_answers {
        assert_hidden(a, &candles);
    }
    assert_contains(&mark_answers.join("\n"), "\"drawings\":[{");
    for (name, args) in calls {
        answers.push(h.raw(name, args).await.1);
    }
    assert_eq!(answers.len(), 24);
    assert_eq!(answers[22], json!({ "path": saved }).to_string());
    for a in &answers {
        assert_hidden(a, &candles);
    }
    let all = answers.join("\n");
    // The session did reach the end and the indicator values are index prices.
    assert_contains(&all, "\"stopped\":\"caughtUp\"");
    assert_contains(&all, "\"kind\":\"hline\"");
    assert_contains(&all, "\"bar\":\"bar ");
    assert_contains(&all, "\"trades\":[{");
    assert_contains(&all, "\"ind\":{");
    assert_contains(&all, "\"omittedBars\"");
    assert_contains(&all, "\"candidate\":{");

    // No number is of the real magnitudes: the price, the volume or the real MACD.
    let real_price = 61_443.01;
    let real_volume =
        candles.iter().map(|c| c.volume as f64).sum::<f64>() / candles.len() as f64 / 1e5;
    let mut numbers = Vec::new();
    for a in &answers {
        if let Ok(v) = serde_json::from_str::<Value>(a) {
            all_numbers(&v, &mut numbers);
        }
    }
    assert!(numbers.len() > 1000, "{}", numbers.len());
    for x in &numbers {
        for real in [real_price, real_volume] {
            let far = x.abs() < real / 2.0 || x.abs() > real * 2.0;
            assert!(far, "{x} is near the real {real}");
        }
    }
    // The real MACD of the same bars, from a plain session over them.
    h.begin(false).await;
    let plain = h
        .call(
            "replay_status",
            json!({ "lastBars": 50, "indicators": [{ "module": "builtin.macd" }] }),
        )
        .await;
    let real_macd = median_abs(&plain, "builtin.macd");
    let anon: Value = serde_json::from_str(&answers[1]).unwrap();
    let anon_macd = median_abs(&anon, "builtin.macd");
    assert!(real_macd > 20.0, "{real_macd}");
    let expected = real_macd * 100.0 / (candles[CONTEXT].close as f64 / 100.0);
    assert!(
        anon_macd > expected / 2.0 && anon_macd < expected * 2.0,
        "the anonymized MACD {anon_macd} is not of index magnitude {expected}"
    );
    assert!(
        anon_macd < real_macd / 2.0,
        "{anon_macd} is near the real MACD {real_macd}"
    );
}

/// Every number of `v`, including decimal strings such as index prices and volumes.
fn all_numbers(v: &Value, out: &mut Vec<f64>) {
    match v {
        Value::Number(n) => out.extend(n.as_f64()),
        Value::String(s) => out.extend(s.parse::<f64>().ok()),
        Value::Array(a) => a.iter().for_each(|x| all_numbers(x, out)),
        Value::Object(o) => o.values().for_each(|x| all_numbers(x, out)),
        _ => {}
    }
}

/// The median absolute value of every series of indicator `key` over the bars of `status`.
fn median_abs(status: &Value, key: &str) -> f64 {
    let mut all = Vec::new();
    for b in status["bars"].as_array().unwrap() {
        for v in b["ind"][key].as_object().unwrap().values() {
            all.extend(v.as_f64().map(f64::abs));
        }
    }
    assert!(!all.is_empty());
    all.sort_by(f64::total_cmp);
    all[all.len() / 2]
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

/// `candles` with every price divided by `d`, so the session's reference is another price.
fn divided(candles: Vec<Candle>, d: i64) -> Vec<Candle> {
    candles
        .into_iter()
        .map(|c| Candle {
            open: c.open / d,
            high: c.high / d,
            low: c.low / d,
            close: c.close / d,
            ..c
        })
        .collect()
}

/// A level outside 0.0001 ..= 100000.0000 gets one fixed refusal, so the refusals cannot
/// be used to search for the reference price (and with it the pair and the date).
#[tokio::test]
async fn an_out_of_range_index_gets_one_answer_whatever_the_price() {
    let ladder = [
        "0",
        "0.0000",
        "100000.0001",
        "100001",
        "123456789.5",
        "999999999999",
    ];
    let mut runs = Vec::new();
    // References 61443.01 and about 0.50.
    for d in [1, 122_886] {
        let h = harness(divided(history(40), d), now_after(40)).await;
        let begun = h.begin(true).await;
        assert_eq!(begun["state"]["close"], "100.0000");
        let mut answers = Vec::new();
        let mut calls = Vec::new();
        for l in ladder {
            let (stop, take) = (json!({ "stop": l }), json!({ "take": l }));
            calls.push((
                "replay_open_trade",
                json!({ "side": "buy", "stop": l, "take": "110" }),
            ));
            calls.push((
                "replay_open_trade",
                json!({ "side": "buy", "stop": "90", "take": l }),
            ));
            calls.push(("replay_edit_trade", stop));
            calls.push(("replay_edit_trade", take));
        }
        for (name, args) in &calls {
            answers.push(h.raw(name, args.clone()).await);
        }
        let opened = json!({ "side": "buy", "stop": "90", "take": "110" });
        let (failed, _) = h.raw("replay_open_trade", opened).await;
        answers.push((failed, String::new()));
        for (name, args) in &calls {
            answers.push(h.raw(name, args.clone()).await);
        }
        runs.push(answers);
    }
    assert_eq!(runs[0], runs[1]);
    let range = "a level must be between 0.0001 and 100000.0000";
    let n = 4 * ladder.len();
    assert_eq!(runs[0][n], (false, String::new()), "the trade opened");
    for (i, a) in runs[0].iter().enumerate().filter(|(i, _)| *i != n) {
        // Without a trade an edit has nothing to edit, whatever the level.
        let plain_edit = i < n && i % 4 >= 2;
        let want = if plain_edit {
            "no trade is open; replay_open_trade opens one"
        } else {
            range
        };
        assert_eq!(*a, (true, want.to_owned()), "answer {i}");
    }
}

/// Last bar the catch-up run of the leak script reaches.
const LAST: usize = 150;

/// What one run of the leak script gave: every answer as the agent reads it (the harness's
/// folder replaced by `<dir>`), the saved file, and the last bar it revealed.
struct Run {
    answers: Vec<String>,
    file: Vec<u8>,
    last_bar: usize,
}

/// The number of the last revealed bar from a state's cut: a label or a close time.
fn bar_of(cut: &Value) -> usize {
    match cut {
        Value::String(label) => {
            let n = label
                .strip_prefix("bar ")
                .unwrap()
                .split(',')
                .next()
                .unwrap();
            n.parse().unwrap()
        }
        v => ((v.as_i64().unwrap() - START) / H - 1) as usize,
    }
}

/// A scripted session of about 50 calls covering every tool; with `catch_up` it steps to
/// the newest bar and tries the tools there too.
async fn script(h: &Harness, anonymize: bool, catch_up: bool) -> Run {
    let dir = h.dir.path().to_str().unwrap().to_owned();
    // An answer is JSON text, so a Windows path has its backslashes doubled in it.
    let escaped = serde_json::to_string(&dir).unwrap();
    let escaped = escaped[1..escaped.len() - 1].to_owned();
    let mut answers = Vec::new();
    let mut say = |r: (bool, String)| {
        let v = serde_json::from_str::<Value>(&r.1).unwrap_or(Value::Null);
        let text = r.1.replace(&escaped, "<dir>").replace(&dir, "<dir>");
        answers.push(format!("{}:{}", r.0, text.replace("<dir>\\\\", "<dir>/")));
        v
    };
    let indicators = json!([
        { "module": "builtin.ema", "params": { "period": 9 } },
        { "module": "builtin.rsi" },
        { "module": "builtin.macd" },
        { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } },
        { "module": "builtin.bollinger" }
    ]);
    let added = json!([
        { "module": "builtin.vwap" },
        { "module": "builtin.atr" },
        { "module": "builtin.stoch" },
        { "module": "builtin.volume_ma" }
    ]);
    let marker = json!({ "marker": { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 }, "shapes": ["up"] } });
    let with_scale = |mut a: Value| {
        if !anonymize {
            a["priceScale"] = json!(2);
        }
        a
    };
    let begin =
        json!({ "symbol": "BTCUSDT", "base": "1h", "start": START, "anonymize": anonymize });
    say(h.raw("replay_begin", json!({ "symbol": "BTCUSDT", "base": "1h", "start": START + 1, "anonymize": anonymize })).await);
    say(h.raw("replay_begin", begin.clone()).await);
    say(h.raw("replay_begin", begin).await);
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        )
        .await);
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 200, "indicators": added }),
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
    // Higher timeframes at a cut inside their bars, with indicators.
    let higher = |tf: &str| json!({ "timeframe": tf, "lastBars": 30, "indicators": indicators });
    say(h.raw("replay_status", higher("4h")).await);
    say(h.raw("replay_status", higher("1d")).await);
    say(h
        .raw(
            "replay_status",
            json!({ "timeframe": "4h", "newOnly": true }),
        )
        .await);
    say(h
        .raw("replay_open_trade", open_args(&st2, "buy", 992, 1015))
        .await);
    say(h.raw("replay_edit_trade", json!({})).await);
    say(h
        .raw(
            "replay_edit_trade",
            with_scale(json!({ "take": level(&st2, 1030) })),
        )
        .await);
    say(h
        .raw(
            "replay_edit_trade",
            with_scale(json!({ "stop": level(&st2, 991), "take": level(&st2, 1031) })),
        )
        .await);
    say(h.raw("replay_step", json!({ "bars": 40 })).await);
    let new = say(h
        .raw(
            "replay_status",
            json!({ "newOnly": true, "lastBars": 10, "indicators": indicators }),
        )
        .await);
    assert_eq!(new["omittedBars"], 30, "{new}");
    say(h
        .raw(
            "replay_status",
            json!({ "newOnly": true, "indicators": indicators }),
        )
        .await);
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 30, "indicators": indicators }),
        )
        .await);
    say(h.raw("replay_close_trade", json!({})).await);
    // Marks: each kind of drawing, an erase, a note, an indicator on and off, the list, and a
    // status after each.
    let marks = [
        ("replay_draw", draw_level(anonymize, level(&st2, 995))),
        (
            "replay_draw",
            draw_span(
                anonymize,
                "trend",
                (1, level(&st2, 990)),
                (3, level(&st2, 1005)),
            ),
        ),
        (
            "replay_draw",
            draw_span(
                anonymize,
                "zone",
                (-3, level(&st2, 985)),
                (2, level(&st2, 1010)),
            ),
        ),
        (
            "replay_draw",
            draw_span(
                anonymize,
                "trend",
                (1, level(&st2, 990)),
                (500, level(&st2, 1005)),
            ),
        ),
        ("replay_erase", json!({ "id": "d2" })),
        (
            "replay_note",
            json!({ "text": "range between the level and the zone" }),
        ),
        ("replay_indicators", json!({})),
        (
            "replay_indicator_on",
            json!({ "module": "builtin.ema", "params": { "period": 5 } }),
        ),
        (
            "replay_indicator_on",
            json!({ "module": "builtin.bollinger" }),
        ),
        ("replay_indicator_off", json!({ "id": "i1" })),
    ];
    for (name, args) in marks {
        say(h.raw(name, args).await);
        say(h.raw("replay_status", json!({ "lastBars": 3 })).await);
    }
    say(h
        .raw(
            "replay_status",
            json!({ "timeframe": "4h", "newOnly": true, "indicators": indicators }),
        )
        .await);
    say(h
        .raw("replay_status", json!({ "timeframe": "1d", "lastBars": 3 }))
        .await);
    say(h
        .raw(
            "replay_step",
            json!({ "bars": 8, "until": { "touch": { "drawing": "d1" } } }),
        )
        .await);
    // A touch of a session zone (d3) and of a session trend line (d4), flat at the close.
    let now = say(h.raw("replay_status", json!({ "lastBars": 1 })).await)["state"].clone();
    let flat = draw_span(
        anonymize,
        "trend",
        (1, level(&now, 1000)),
        (3, level(&now, 1000)),
    );
    say(h.raw("replay_draw", flat).await);
    say(h
        .raw(
            "replay_step",
            json!({ "bars": 8, "until": { "touch": { "drawing": "d3" } } }),
        )
        .await);
    say(h
        .raw(
            "replay_step",
            json!({ "bars": 8, "until": { "touch": { "drawing": "d4" } } }),
        )
        .await);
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
    say(h
        .raw(
            "replay_status",
            json!({ "newOnly": true, "indicators": indicators }),
        )
        .await);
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
    say(h
        .raw("replay_step", json!({ "bars": 6, "until": marker }))
        .await);
    // One more bar, so the final cut of the shorter run falls inside a 4h and a 1d bar.
    say(h.raw("replay_step", json!({})).await);
    if catch_up {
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
        say(h.raw("replay_step", json!({})).await);
        let late = say(h
            .raw("replay_note", json!({ "text": "after the end" }))
            .await);
        assert!(late.is_null(), "a mark after catching up is refused");
        say(h
            .raw("replay_step", json!({ "bars": 3, "until": marker }))
            .await);
        say(h
            .raw("replay_open_trade", open_args(&st4, "buy", 900, 1500))
            .await);
        say(h
            .raw(
                "replay_edit_trade",
                with_scale(json!({ "stop": level(&st4, 950) })),
            )
            .await);
        say(h.raw("replay_close_trade", json!({})).await);
    }
    say(h
        .raw(
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        )
        .await);
    say(h
        .raw(
            "replay_status",
            json!({ "timeframe": "4h", "lastBars": 200, "indicators": indicators }),
        )
        .await);
    say(h
        .raw(
            "replay_status",
            json!({ "timeframe": "1d", "lastBars": 20, "indicators": indicators }),
        )
        .await);
    say(h.raw("replay_status", json!({ "timeframe": "30m" })).await);
    let last = say(h.raw("replay_status", json!({ "lastBars": 5 })).await);
    let path = h.dir.path().join("leak.replay");
    say(h.raw("replay_save", json!({ "path": path })).await);
    say(h.raw("replay_save", json!({ "path": path })).await);
    say(h.raw("replay_end", json!({})).await);
    say(h.raw("replay_end", json!({})).await);
    Run {
        answers,
        file: std::fs::read(&path).unwrap(),
        last_bar: bar_of(&last["state"]["cut"]),
    }
}

/// The newest candles the store holds for the pair.
async fn stored(h: &Harness) -> Vec<Candle> {
    let id = pair();
    let page = h
        .engine
        .load_chart(&id, sandchart_core::Timeframe::H1, None);
    page.await.unwrap().candles
}

/// The cut after bar `last` falls inside a 4h and a 1d bar, so the script's final higher
/// statuses show a forming bar.
fn assert_inside_higher_bars(last: usize) {
    let cut = START + (last as i64 + 1) * H;
    assert_ne!(
        cut % (4 * H),
        0,
        "the final cut after bar {last} closes a 4h bar"
    );
    assert_ne!(cut % (24 * H), 0, "the final cut closes a 1d bar");
}

fn assert_same(a: &Run, b: &Run, what: &str) {
    assert!(a.answers.len() >= 40, "{} calls", a.answers.len());
    for (i, (x, y)) in a.answers.iter().zip(&b.answers).enumerate() {
        assert_eq!(x, y, "answer {i} differs ({what})");
    }
    assert_eq!(a.answers.len(), b.answers.len());
    assert!(a.file == b.file, "the saved files differ ({what})");
    let all = a.answers.join("\n");
    assert_contains(&all, "\"stopped\":\"candidate\"");
    assert_contains(&all, "\"levels\":[{");
    assert_contains(&all, "<dir>/leak.replay");
}

/// The acceptance test of ADR 0009, over two exchanges that agree up to the last bar the
/// script reveals, byte for byte in every answer and in the saved file, anonymized or not:
///
/// * the session's own unrevealed bars differ: after a common prefix up to the last bar
///   the script reveals, each exchange has 1000 more closed bars of its own (the clock is
///   after them), which the session holds and the store caches;
/// * at catch-up: one exchange ends at the last bar, the other has 1000 more bars that are
///   not closed at the clock, which only the store holds.
#[tokio::test]
async fn no_answer_depends_on_bars_after_the_cut() {
    for anonymize in [true, false] {
        let what = format!("unrevealed bars differ, anonymize {anonymize}");
        let first = walk(0, CONTEXT + 1400, 7);
        let now = T0 + first.len() as i64 * H + H / 2;
        let a = harness(first.clone(), now).await;
        let ra = script(&a, anonymize, false).await;
        assert_inside_higher_bars(ra.last_bar);
        let k = CONTEXT + ra.last_bar;
        assert!(
            ra.last_bar >= 50 && k + 1000 < first.len(),
            "{}",
            ra.last_bar
        );
        let mut second = first[..=k].to_vec();
        second.extend(walk(k + 1, first.len() - k - 1, 99));
        let b = harness(second.clone(), now).await;
        let rb = script(&b, anonymize, false).await;
        assert_eq!(rb.last_bar, ra.last_bar);
        // The differing bars are cached in both runs, so the test is not vacuous.
        let (sa, sb) = (stored(&a).await, stored(&b).await);
        let newest = |c: &[Candle]| c.last().unwrap().open_time;
        assert!(newest(&sa) >= T0 + (k + 1000) as i64 * H);
        assert_eq!(newest(&sa), newest(&sb));
        assert_ne!(sa, sb);
        assert_same(&ra, &rb, &what);

        let what = format!("catch-up, anonymize {anonymize}");
        let ends = history(LAST);
        let mut more = ends.clone();
        more.extend(walk(CONTEXT + LAST + 1, 1000, 99));
        let a = harness(ends.clone(), now_after(LAST)).await;
        let ra = script(&a, anonymize, true).await;
        let b = harness(more.clone(), now_after(LAST)).await;
        let rb = script(&b, anonymize, true).await;
        assert_eq!(ra.last_bar, LAST);
        assert_inside_higher_bars(ra.last_bar);
        // The longer exchange's bars after the cut did reach the cache.
        assert!(newest(&stored(&b).await) > START + LAST as i64 * H);
        assert_same(&ra, &rb, &what);
        let all = ra.answers.join("\n");
        assert_contains(&all, "\"stopped\":\"caughtUp\"");
        // The script reaches the new fields: a candidate, closed trades, values on bars.
        assert_contains(&all, "\"candidate\":{");
        assert_contains(&all, "\"trades\":[{");
        assert_contains(&all, "\"ind\":{");
        assert_contains(&all, "\"drawings\":[{");
        assert_contains(&all, "\"activeIndicators\":[{");
        assert_contains(&all, "\"partial\":true");
        // The session's zone and trend line were touched.
        assert_contains(&all, "\"drawing\":\"d3\"");
        assert_contains(&all, "\"drawing\":\"d4\"");
        let file: Value = serde_json::from_slice(&ra.file).unwrap();
        assert_eq!(file["version"], 3, "the saved file has the marks");
    }
}

#[tokio::test]
async fn validation_errors_say_what_to_fix() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(false).await["state"].clone();
    let close = st["close"].as_i64().unwrap();
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": close - 100, "take": close + 100 }),
        )
        .await;
    assert_eq!(e, "priceScale is required with ticks: the pair's is 2");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": "99.5", "take": close + 100, "priceScale": 2 }),
        )
        .await;
    assert_eq!(e, "stop must be integer ticks at the pair's priceScale 2");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": close - 100, "take": close + 100, "priceScale": 3 }),
        )
        .await;
    assert_eq!(
        e,
        "priceScale must be 2, the price scale of binance/BTCUSDT (prices are ticks at it), not 3"
    );
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "buy", "stop": close + 100, "take": close + 200, "priceScale": 2 }),
        )
        .await;
    assert_eq!(
        e,
        format!(
            "a buy needs its stop below the entry and its take above it: entry {close} ({}) \
             (the last close), stop {} ({}), take {} ({}) as applied",
            price(close),
            close + 100,
            price(close + 100),
            close + 200,
            price(close + 200)
        )
    );
    let six = Value::Array(vec![json!({ "module": "builtin.sma" }); 6]);
    let e = h.fail("replay_status", json!({ "indicators": six })).await;
    assert_eq!(e, "at most 5 indicators, not 6");
    for n in [0, 201] {
        let e = h.fail("replay_status", json!({ "lastBars": n })).await;
        assert_eq!(e, format!("lastBars must be 1 to 200, not {n}"));
    }
    for n in [0, 5001] {
        let e = h.fail("replay_step", json!({ "bars": n })).await;
        assert_eq!(e, format!("bars must be 1 to 5000, not {n}"));
    }
    let e = h
        .fail(
            "replay_status",
            json!({ "indicators": [{ "module": "builtin.nope" }] }),
        )
        .await;
    assert_eq!(
        e,
        "no indicator \"builtin.nope\"; available: builtin.sma, builtin.ema, \
         builtin.bollinger, builtin.rsi, builtin.macd, builtin.setups, builtin.vwap, \
         builtin.atr, builtin.stoch, builtin.volume_ma"
    );
    let e = h
        .fail(
            "replay_step",
            json!({ "until": { "marker": { "module": "builtin.nope" } } }),
        )
        .await;
    assert_contains(&e, "no indicator \"builtin.nope\"");
    h.call("replay_end", json!({})).await;

    // A sell in a session that allows shorts needs its stop above the entry.
    let begun = h
        .call(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START, "allowShort": true }),
        )
        .await;
    assert_eq!(begun["state"]["close"], "100.0000");
    let e = h
        .fail(
            "replay_open_trade",
            json!({ "side": "sell", "stop": "99", "take": "98" }),
        )
        .await;
    assert_eq!(
        e,
        "a sell needs its stop above the entry and its take below it: entry 100.0000 \
         (the last close), stop 99.0000, take 98.0000 as applied"
    );
}

/// Matches a klines request that pages back (`endTime` set).
struct PagesBack;

impl wiremock::Match for PagesBack {
    fn matches(&self, req: &wiremock::Request) -> bool {
        req.url.query_pairs().any(|(k, _)| k == "endTime")
    }
}

#[tokio::test]
async fn a_page_that_fails_to_load_before_the_start_is_reported() {
    // The newest page holds bars 1000 to 1999; the start is bar 600.
    let h = harness(history(1399), now_after(1399)).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/klines"))
        .and(PagesBack)
        .respond_with(ResponseTemplate::new(500).set_body_string("busy"))
        .with_priority(1)
        .mount(&h.mock)
        .await;
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
        )
        .await;
    let prefix = "the bars back to the start could not be loaded: ";
    assert!(e.starts_with(prefix), "{e}");
    assert_contains(&e, "500");
    // No session was started.
    let e = h.fail("replay_status", json!({})).await;
    assert_eq!(e, "no replay session is running; replay_begin starts one");
}

#[tokio::test]
async fn an_anonymized_answer_that_names_the_pair_is_withheld() {
    let h = harness(history(40), now_after(40)).await;
    let named = line("btcusdt-top", DrawingBody::Hline { p: 6_500_000 });
    h.engine.save_drawing(named).await.unwrap();
    h.begin(true).await;
    let e = h.fail("replay_status", json!({})).await;
    assert_eq!(e, "the answer was withheld because it named the pair");
    // A plain session shows it.
    h.call("replay_end", json!({})).await;
    h.begin(false).await;
    let got = h.call("replay_status", json!({})).await;
    assert_contains(&got["levels"].to_string(), "btcusdt-top");
}

/// Warm-up bars, before an indicator's first full window, hold `null` in `ind`.
#[tokio::test]
async fn ind_is_null_before_the_first_full_window() {
    let h = harness(history(5), now_after(5)).await;
    h.begin(false).await;
    // 501 bars are revealed (500 of context and bar 0); the last 200 are bars 301 to 500 of
    // them, and an EMA of 400 has its first value on bar 399.
    let st = h
        .call(
            "replay_status",
            json!({ "lastBars": 200, "indicators": [{ "module": "builtin.ema", "params": { "period": 400 } }] }),
        )
        .await;
    let ema = ind(&st, "builtin.ema", "ema");
    assert_eq!(ema.len(), 200);
    let nulls = ema.iter().take_while(|v| v.is_null()).count();
    assert_eq!(nulls, 98);
    assert!(ema[98..].iter().all(Value::is_f64));
}

/// A candidate marker's text with a digit is withheld in an anonymized session, as in
/// `replay_status`; a plain session shows it.
#[tokio::test]
async fn a_candidate_marker_text_with_a_digit_is_withheld_when_anonymized() {
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../indicators/target/wasm32-wasip2/release/testguest_markers.wasm");
    let bytes = std::fs::read(&wasm).expect("build the test guests first (AGENTS.md)");
    // The guest puts an up marker with the bar's index as text on every bar.
    let until = json!({ "until": { "marker": { "module": "test.markers" } } });
    for anonymize in [false, true] {
        let h = harness(history(5), now_after(5)).await;
        h.engine.install_indicator(bytes.clone()).await.unwrap();
        h.begin(anonymize).await;
        let stepped = h.call("replay_step", until.clone()).await;
        assert_eq!(stepped["stopped"], "candidate");
        let marks = &stepped["candidate"]["markers"];
        match anonymize {
            false => assert_eq!(marks, &json!([{ "shape": "up", "text": "501" }])),
            true => assert_eq!(marks, &json!([{ "shape": "up", "text": null }])),
        }
    }
}

/// A status the agent did not get (withheld) does not count as a look: `newOnly` still
/// shows the bars it would have shown.
#[tokio::test]
async fn a_withheld_status_does_not_advance_new_only() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(true).await;
    h.call("replay_status", json!({ "lastBars": 1 })).await;
    h.call("replay_step", json!({ "bars": 3 })).await;
    let named = line("btcusdt-top", DrawingBody::Hline { p: 6_500_000 });
    h.engine.save_drawing(named).await.unwrap();
    let e = h.fail("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(e, "the answer was withheld because it named the pair");
    h.engine.delete_drawing("btcusdt-top").await.unwrap();
    let got = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(got["bars"].as_array().unwrap().len(), 3, "{got}");
}

/// A status that fails after its bars were read does not count as a look either.
#[tokio::test]
async fn a_failed_status_does_not_advance_new_only() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(false).await;
    h.call("replay_status", json!({ "lastBars": 1 })).await;
    h.call("replay_step", json!({ "bars": 3 })).await;
    // The drawings cannot be read: the levels, the last part of the answer, fail.
    let conn = rusqlite::Connection::open(h.dir.path().join("sandchart.db")).unwrap();
    conn.execute_batch("ALTER TABLE drawings RENAME TO drawings_away")
        .unwrap();
    h.fail("replay_status", json!({ "newOnly": true })).await;
    conn.execute_batch("ALTER TABLE drawings_away RENAME TO drawings")
        .unwrap();
    let got = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(got["bars"].as_array().unwrap().len(), 3, "{got}");
}

/// Holds the database's write lock, as the app's long write would, until dropped. Each use
/// waits out the store's real busy timeout (5 s) before the write fails: the timeout is the
/// store's own, and a lock that outlasts it is the failure under test.
fn hold_write_lock(h: &Harness) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(h.dir.path().join("sandchart.db")).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn
}

/// A step that stood but could not be published (the database stayed locked past the
/// store's busy timeout) says that the session moved. An engine error in the middle of a
/// step cannot be provoked through the tools (an indicator that fails is refused at
/// install); `step_failed` words both the same way and is tested in `agent_wire`.
#[tokio::test]
async fn a_step_that_stood_but_failed_to_publish_says_the_session_moved() {
    let h = harness(history(40), now_after(40)).await;
    let moved = "; the session moved, and replay_status shows where it is";
    h.begin(false).await;
    let lock = hold_write_lock(&h);
    let e = h.fail("replay_step", json!({ "bars": 2 })).await;
    lock.execute_batch("COMMIT").unwrap();
    assert!(e.ends_with(moved), "{e}");
    assert_contains(&e, "locked");
    let st = h.call("replay_status", json!({ "lastBars": 1 })).await;
    assert_eq!(st["state"]["cut"], START + 3 * H, "two bars were revealed");
    h.call("replay_end", json!({})).await;
    // Anonymized, the store's message is hidden.
    h.begin(true).await;
    let lock = hold_write_lock(&h);
    let e = h.fail("replay_step", json!({})).await;
    lock.execute_batch("COMMIT").unwrap();
    assert_eq!(
        e,
        format!(
            "the replay refused this request; the details are hidden in an anonymized \
             session, and replay_status shows where the session is{moved}"
        )
    );
}

#[tokio::test]
async fn levels_leave_out_lines_drawn_past_the_cut() {
    let h = harness(history(80), now_after(80)).await;
    h.begin(false).await;
    let ids = |v: &Value| -> Vec<String> {
        v["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let got = h.call("replay_status", json!({})).await;
    assert_eq!(ids(&got), ["channel-1", "hline-1", "hray-1", "trend-1"]);
    let channel = &got["levels"][0];
    assert_eq!(got["levels"][2]["kind"], "hray");
    assert_eq!(got["levels"][2]["levelDecimal"], "60200.00");
    assert_eq!(got["levels"][3]["kind"], "trend");
    assert_eq!(channel["kind"], "channel");
    assert_eq!(channel["upperDecimal"], "61000.00");
    assert_eq!(channel["lowerDecimal"], "60000.00");
    // Their late anchors are on bar 50: listed once bar 50 is revealed (the cut is its close).
    h.call("replay_step", json!({ "bars": 49 })).await;
    let got = h.call("replay_status", json!({})).await;
    assert_eq!(ids(&got), ["channel-1", "hline-1", "hray-1", "trend-1"]);
    h.call("replay_step", json!({})).await;
    let got = h.call("replay_status", json!({})).await;
    assert_eq!(
        ids(&got),
        [
            "channel-1",
            "channel-late",
            "hline-1",
            "hray-1",
            "trend-1",
            "trend-late"
        ]
    );
}

#[tokio::test]
async fn scale_free_indicator_values_match_the_plain_session() {
    // Prices with a reference of 20000.00 and only even ticks, so every index price is
    // exact and RSI on index prices equals RSI on real prices.
    let raw = history(80);
    let r = raw[CONTEXT].close;
    let even = |p: i64| 2 * (p - r) + 2_000_000;
    let candles: Vec<Candle> = raw
        .iter()
        .map(|c| Candle {
            open: even(c.open),
            high: even(c.high),
            low: even(c.low),
            close: even(c.close),
            ..*c
        })
        .collect();
    let h = harness(candles, now_after(80)).await;
    let rsi = json!({ "lastBars": 60, "indicators": [{ "module": "builtin.rsi" }] });
    let values = |v: &Value| -> Vec<f64> {
        ind(v, "builtin.rsi", "rsi")
            .iter()
            .filter_map(Value::as_f64)
            .collect()
    };
    h.begin(true).await;
    h.call("replay_step", json!({ "bars": 30 })).await;
    let anon = values(&h.call("replay_status", rsi.clone()).await);
    h.call("replay_end", json!({})).await;
    h.begin(false).await;
    h.call("replay_step", json!({ "bars": 30 })).await;
    let plain = values(&h.call("replay_status", rsi).await);
    assert_eq!(anon.len(), plain.len());
    assert!(anon.len() > 40);
    for (a, p) in anon.iter().zip(&plain) {
        assert!((a - p).abs() <= 1e-6 * p.abs(), "{a} vs {p}");
    }
}

/// The owner's preset of the usual test session.
fn preset(pair: &str, start: i64, anonymize: bool, allow_short: bool) -> Preset {
    Preset::parse(pair, "1h", &start.to_string(), anonymize, allow_short).unwrap()
}

#[tokio::test]
async fn preset_begin_takes_no_arguments() {
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    let text = h.client.peer_info().unwrap().instructions.clone().unwrap();
    assert_contains(&text, "already chosen: call replay_begin with no arguments");
    for field in [
        json!({ "source": "binance" }),
        json!({ "symbol": "BTCUSDT" }),
        json!({ "base": "1h" }),
        json!({ "start": START }),
        json!({ "anonymize": true }),
        json!({ "allowShort": false }),
        json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
    ] {
        let e = h.fail("replay_begin", field.clone()).await;
        assert_eq!(e, PRESET_ONLY, "{field}");
    }
    assert_eq!(
        PRESET_ONLY,
        "this server's session is preset by its owner; call replay_begin with no arguments"
    );
    let begun = h.call("replay_begin", json!({})).await;
    assert_eq!(begun["state"]["close"], "100.0000");
    assert_eq!(begun["anonymized"], true);
    let e = h.fail("replay_begin", json!({ "x": 1 })).await;
    assert_contains(&e, "unknown field `x`");
}

#[tokio::test]
async fn begin_without_a_preset_needs_its_fields() {
    let h = harness(history(40), now_after(40)).await;
    let text = h.client.peer_info().unwrap().instructions.clone().unwrap();
    assert_contains(&text, "you choose the pair and the start");
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(e, "missing field `symbol`");
    let e = h.fail("replay_begin", json!({ "symbol": "BTCUSDT" })).await;
    assert_eq!(e, "missing field `base`");
    let e = h
        .fail("replay_begin", json!({ "symbol": "BTCUSDT", "base": "1h" }))
        .await;
    assert_eq!(e, "missing field `start`");
}

#[tokio::test]
async fn preset_session_runs_and_never_names_the_pair() {
    let candles = history(80);
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(candles.clone(), now_after(80), Some(p)).await;
    let mut seen = vec![h.client.peer_info().unwrap().instructions.clone().unwrap()];
    for t in h.client.list_all_tools().await.unwrap() {
        seen.push(Value::Object((*t.input_schema).clone()).to_string());
    }
    let mut requests = Vec::new();
    let begun = h.call("replay_begin", json!({})).await;
    requests.push(json!({}));
    seen.push(begun.to_string());
    let st = begun["state"].clone();
    let indicators = json!([
        { "module": "builtin.ema", "params": { "period": 5 } },
        { "module": "builtin.macd" },
        { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } }
    ]);
    let calls = [
        (
            "replay_status",
            json!({ "lastBars": 50, "indicators": indicators }),
        ),
        ("replay_step", json!({ "bars": 3 })),
        ("replay_open_trade", open_args(&st, "buy", 990, 1010)),
        ("replay_edit_trade", json!({ "take": "250" })),
        ("replay_step", json!({ "bars": 40 })),
        (
            "replay_status",
            json!({ "newOnly": true, "lastBars": 10, "indicators": indicators }),
        ),
        ("replay_close_trade", json!({})),
        (
            "replay_step",
            json!({ "bars": 5, "until": { "touch": { "drawing": "hline-1" } } }),
        ),
        (
            "replay_step",
            json!({ "bars": 9, "until": { "marker": { "module": "builtin.setups", "params": { "ema": 5, "lookback": 3 } } } }),
        ),
        ("replay_open_trade", open_args(&st, "sell", 1010, 990)),
        ("replay_begin", json!({})),
        ("replay_step", json!({ "bars": 5000 })),
        (
            "replay_status",
            json!({ "lastBars": 200, "indicators": indicators }),
        ),
        ("replay_step", json!({})),
        ("replay_end", json!({})),
    ];
    for (name, args) in calls {
        requests.push(args.clone());
        seen.push(h.raw(name, args).await.1);
    }
    let all = seen.join("\n");
    assert_contains(&all, "\"stopped\":\"caughtUp\"");
    assert_contains(&all, "\"candidate\":{");
    for text in &seen {
        assert_hidden(text, &candles);
    }
    // What the agent sent names nothing either: no pair, no source, no time.
    for r in &requests {
        assert_hidden(&r.to_string(), &candles);
    }
}

#[tokio::test]
async fn preset_begin_errors_are_anonymized() {
    let cannot = "the preset session cannot start: ";
    let unknown = preset("binance/NOPEUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(unknown)).await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(e, format!("{cannot}its pair is unknown"));

    let not_a_bar = preset("binance/BTCUSDT", START + 1, true, false);
    let h = preset_harness(history(40), now_after(40), Some(not_a_bar)).await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(
        e,
        format!("{cannot}its start is not a stored bar of its timeframe")
    );

    let n = 61_000;
    let too_long = preset("binance/BTCUSDT", T0, true, false);
    let h = preset_harness(walk(0, n, 3), T0 + n as i64 * H + H / 2, Some(too_long)).await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(
        e,
        format!("{cannot}its span is longer than this server loads")
    );

    let failing = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(1399), now_after(1399), Some(failing)).await;
    Mock::given(method("GET"))
        .and(path("/api/v3/klines"))
        .and(PagesBack)
        .respond_with(ResponseTemplate::new(500).set_body_string("BTCUSDT busy"))
        .with_priority(1)
        .mount(&h.mock)
        .await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(e, format!("{cannot}its candles could not be loaded"));

    // Not anonymized, the owner's session says what is wrong.
    let plain = preset("binance/BTCUSDT", START + 1, false, false);
    let h = preset_harness(history(40), now_after(40), Some(plain)).await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_contains(&e, "no cached 1h bar opens at");
}

#[tokio::test]
async fn preset_allow_short_and_no_anonymize_are_honoured() {
    let p = preset("binance/BTCUSDT", START, false, true);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    let begun = h.call("replay_begin", json!({})).await;
    assert_eq!(begun["anonymized"], false);
    assert_eq!(begun["allowShort"], true);
    assert_eq!(begun["instrument"]["symbol"], "BTCUSDT");
    let opened = h
        .call(
            "replay_open_trade",
            open_args(&begun["state"], "sell", 1010, 990),
        )
        .await;
    assert_eq!(opened["state"]["openTrade"]["side"], "sell");
    let row = h.engine.agent_sessions().await.unwrap().remove(0);
    assert!(row.allow_short && !row.anonymize);

    // The defaults: anonymized, longs only.
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    let begun = h.call("replay_begin", json!({})).await;
    assert_eq!(begun["anonymized"], true);
    let e = h
        .fail(
            "replay_open_trade",
            open_args(&begun["state"], "sell", 1010, 990),
        )
        .await;
    assert_eq!(
        e,
        "this session takes longs only; its owner did not allow shorts"
    );
}

/// A preset session is played once: after it ended (or a begin started it and then
/// failed), a new begin would replay the same bars with hindsight, so it is refused. A
/// begin refused before the session started may be tried again.
#[tokio::test]
async fn a_preset_session_is_played_once_per_process() {
    let played =
        "this server's preset session has been played; start the server again for a new one";
    let p = preset("binance/BTCUSDT", START, false, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    h.call("replay_begin", json!({})).await;
    h.call("replay_step", json!({ "bars": 5 })).await;
    h.call("replay_end", json!({})).await;
    assert_eq!(h.fail("replay_begin", json!({})).await, played);
    assert_eq!(h.fail("replay_begin", json!({})).await, played);
    let rows = h.engine.agent_sessions().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].active);

    // Refused before it started: the owner's server may be asked again.
    let unknown = preset("binance/NOPEUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(unknown)).await;
    for _ in 0..2 {
        let e = h.fail("replay_begin", json!({})).await;
        assert_eq!(e, "the preset session cannot start: its pair is unknown");
    }

    // Started, then its row could not be written: played.
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    refuse_agent_rows(&h);
    h.fail("replay_begin", json!({})).await;
    assert_eq!(h.fail("replay_begin", json!({})).await, played);
}

/// The store refuses every agent session row, with a message that names the pair and a
/// time, as a failing write could.
fn refuse_agent_rows(h: &Harness) {
    let conn = rusqlite::Connection::open(h.dir.path().join("sandchart.db")).unwrap();
    conn.execute_batch(
        "CREATE TRIGGER no_agent_rows BEFORE INSERT ON agent_sessions \
         BEGIN SELECT RAISE(ABORT, 'BTCUSDT at 1700000000000 refused'); END;",
    )
    .unwrap();
}

/// A trade command that stood but whose row could not be written says the change stands,
/// so the agent does not send it again (a second open would be refused as a trade open).
#[tokio::test]
async fn a_trade_change_that_stood_but_failed_to_publish_says_so() {
    let stands = "; the change stands, and replay_status shows where the session is";
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        let st = h.begin(anonymize).await["state"].clone();
        refuse_agent_rows(&h);
        let e = h
            .fail("replay_open_trade", open_args(&st, "buy", 900, 1100))
            .await;
        assert!(e.ends_with(stands), "{e}");
        assert_eq!(anonymize, !e.contains("BTCUSDT"), "{e}");
        let now = h.call("replay_status", json!({ "lastBars": 1 })).await;
        assert_eq!(now["state"]["openTrade"]["reason"], "open");
        let mut edit = json!({ "take": level(&st, 1200) });
        if !anonymize {
            edit["priceScale"] = json!(2);
        }
        let e = h.fail("replay_edit_trade", edit).await;
        assert!(e.ends_with(stands), "{e}");
        let e = h.fail("replay_close_trade", json!({})).await;
        assert!(e.ends_with(stands), "{e}");
        let now = h.call("replay_status", json!({ "lastBars": 1 })).await;
        assert_eq!(now["state"]["openTrade"], Value::Null);
        assert_eq!(now["state"]["closedTrades"], 1);
    }
}

/// The session started in the engine, but its row could not be written: in a preset
/// anonymized session that is worded like the other begin failures, and nothing stays open.
#[tokio::test]
async fn a_preset_begin_that_cannot_be_published_is_anonymized() {
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    refuse_agent_rows(&h);
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(
        e,
        "the preset session cannot start: its candles could not be loaded"
    );
    let e = h.fail("replay_status", json!({})).await;
    assert_eq!(e, "no replay session is running; replay_begin starts one");
    // Without a preset the detail is shown.
    let h = harness(history(40), now_after(40)).await;
    refuse_agent_rows(&h);
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": START }),
        )
        .await;
    assert_contains(&e, "BTCUSDT at 1700000000000 refused");
}

// ---- Marks: drawings, notes and indicators of the agent's own (agent marks plan, task 3) ----

/// The input coordinate of bar `n` (0 is the bar at the start): its number when anonymized,
/// else its open time.
fn bar_at(anonymize: bool, n: i64) -> Value {
    match anonymize {
        true => json!(n),
        false => json!(START + n * H),
    }
}

/// `args` with the pair's priceScale when prices are ticks.
fn scaled(anonymize: bool, mut args: Value) -> Value {
    if !anonymize {
        args["priceScale"] = json!(2);
    }
    args
}

fn draw_level(anonymize: bool, price: Value) -> Value {
    scaled(anonymize, json!({ "kind": "level", "price": price }))
}

fn draw_span(anonymize: bool, kind: &str, from: (i64, Value), to: (i64, Value)) -> Value {
    scaled(
        anonymize,
        json!({ "kind": kind,
                "from": { "bar": bar_at(anonymize, from.0), "price": from.1 },
                "to": { "bar": bar_at(anonymize, to.0), "price": to.1 } }),
    )
}

/// `text` with the labels of the agent's drawings left out: they are the agent's own input,
/// shown back as written, not something the server tells it.
fn without_labels(text: &str) -> String {
    fn strip(v: &mut Value, in_drawing: bool) {
        match v {
            Value::Object(o) => {
                if in_drawing {
                    o.remove("label");
                }
                for (k, x) in o.iter_mut() {
                    strip(x, in_drawing || k == "drawing" || k == "drawings");
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| strip(x, in_drawing)),
            _ => {}
        }
    }
    match serde_json::from_str::<Value>(text) {
        Ok(mut v) => {
            strip(&mut v, false);
            v.to_string()
        }
        Err(_) => text.to_owned(),
    }
}

#[tokio::test]
async fn replay_indicators_lists_the_modules_with_their_params_and_pane() {
    let h = harness(history(5), now_after(5)).await;
    let got = h.call("replay_indicators", json!({})).await;
    let list = got["indicators"].as_array().unwrap();
    let find = |id: &str| list.iter().find(|i| i["id"] == id).unwrap().clone();
    let ema = find("builtin.ema");
    assert_eq!(ema["pane"], "price");
    assert_eq!(ema["name"], "EMA");
    assert_eq!(ema["params"][0]["id"], "period");
    assert_eq!(
        ema["params"][0]["kind"],
        json!({ "int": { "min": 1, "max": 1000 } })
    );
    assert_eq!(ema["series"][0]["id"], "ema");
    assert_eq!(find("builtin.rsi")["pane"], "own");
    assert_eq!(find("builtin.setups")["series"][0]["kind"], "markers");
}

#[tokio::test]
async fn draw_erase_note_and_indicators_happy_path() {
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        let st = h.begin(anonymize).await["state"].clone();
        h.call("replay_step", json!({ "bars": 3 })).await;
        let mut lv = draw_level(anonymize, level(&st, 990));
        lv["label"] = json!("support");
        let d1 = h.call("replay_draw", lv).await;
        assert_eq!(d1["id"], "d1");
        let d = &d1["drawing"];
        assert_eq!(
            (d["id"].clone(), d["kind"].clone()),
            (json!("d1"), json!("level"))
        );
        assert_eq!(d["label"], "support");
        assert_eq!(d["since"], bar_at(anonymize, 3));
        match anonymize {
            true => assert_eq!(d["level"], "99.0000"),
            false => {
                let p = history(40)[CONTEXT].close * 990 / 1000;
                assert_eq!(
                    (d["level"].clone(), d["levelDecimal"].clone()),
                    (json!(p), json!(price(p)))
                );
            }
        }
        let d2 = h
            .call(
                "replay_draw",
                draw_span(
                    anonymize,
                    "trend",
                    (1, level(&st, 995)),
                    (3, level(&st, 1000)),
                ),
            )
            .await;
        assert_eq!(d2["id"], "d2");
        assert_eq!(d2["drawing"]["kind"], "trend");
        assert_eq!(d2["drawing"]["extend"], true);
        assert_eq!(d2["drawing"]["from"]["bar"], bar_at(anonymize, 1));
        assert!(
            !d2["drawing"]["level"].is_null(),
            "a trend has a level at the cut"
        );
        let mut zone = draw_span(
            anonymize,
            "zone",
            (0, level(&st, 980)),
            (2, level(&st, 1010)),
        );
        zone["extend"] = json!(false);
        let d3 = h.call("replay_draw", zone).await;
        assert_eq!(d3["drawing"]["extend"], false);
        assert!(d3["drawing"].get("level").is_none(), "a zone has no level");
        let left = h.call("replay_erase", json!({ "id": "d2" })).await;
        let ids: Vec<&Value> = left["drawings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| &d["id"])
            .collect();
        assert_eq!(ids, [&json!("d1"), &json!("d3")]);
        let noted = h
            .call("replay_note", json!({ "text": "holding above support" }))
            .await;
        let cut = h.call("replay_status", json!({ "lastBars": 1 })).await["state"]["cut"].clone();
        assert_eq!(noted, json!({ "ok": true, "bar": cut, "notes": 1 }));
        let on = h
            .call(
                "replay_indicator_on",
                json!({ "module": "builtin.ema", "params": { "period": 5 } }),
            )
            .await;
        assert_eq!(
            on,
            json!({ "id": "i1", "active": [{ "id": "i1", "module": "builtin.ema", "params": { "period": 5 } }] })
        );
        let status = h.call("replay_status", json!({ "lastBars": 3 })).await;
        assert_eq!(
            status["state"]["marks"],
            json!({ "drawings": 2, "notes": 1, "indicators": 1 })
        );
        assert_eq!(status["drawings"].as_array().unwrap().len(), 2);
        assert_eq!(status["activeIndicators"], on["active"]);
        assert!(status["bars"][2]["ind"]["i1"]["ema"].is_f64(), "{status}");
        assert!(
            !status.to_string().contains("holding above"),
            "a note is not echoed"
        );
        let off = h.call("replay_indicator_off", json!({ "id": "i1" })).await;
        assert_eq!(off, json!({ "active": [] }));
        // The app reads them from the row.
        let row = h.engine.agent_sessions().await.unwrap().remove(0);
        assert_eq!(
            row.marks.len(),
            7,
            "three draws, an erase, a note, on and off"
        );
    }
}

#[tokio::test]
async fn status_shows_active_indicators_without_being_asked() {
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        h.begin(anonymize).await;
        h.call("replay_indicator_on", json!({ "module": "builtin.rsi" }))
            .await;
        h.call(
            "replay_indicator_on",
            json!({ "module": "builtin.ema", "params": { "period": 9 } }),
        )
        .await;
        h.call("replay_step", json!({ "bars": 2 })).await;
        let st = h
            .call(
                "replay_status",
                json!({ "lastBars": 4, "indicators": [{ "module": "builtin.ema", "params": { "period": 9 } }] }),
            )
            .await;
        // Asked for and switched on: the same values under both keys.
        assert_eq!(ind(&st, "i2", "ema"), ind(&st, "builtin.ema", "ema"));
        assert!(ind(&st, "i1", "rsi").iter().all(Value::is_f64));
        let ids: Vec<&Value> = st["activeIndicators"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| &i["id"])
            .collect();
        assert_eq!(ids, [&json!("i1"), &json!("i2")]);
    }
}

#[tokio::test]
async fn more_than_five_indicators_in_one_answer_is_refused() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(true).await;
    for _ in 0..3 {
        h.call("replay_indicator_on", json!({ "module": "builtin.sma" }))
            .await;
    }
    let three = json!([{ "module": "builtin.ema" }, { "module": "builtin.rsi" }, { "module": "builtin.macd" }]);
    let e = h
        .fail("replay_status", json!({ "indicators": three }))
        .await;
    assert_eq!(
        e,
        "at most 5 indicators in one answer: 3 are on, 3 were asked for"
    );
    let two = json!([{ "module": "builtin.ema" }, { "module": "builtin.rsi" }]);
    h.call("replay_status", json!({ "indicators": two })).await;
}

#[tokio::test]
async fn drawing_a_bar_that_is_not_revealed_is_refused() {
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        let st = h.begin(anonymize).await["state"].clone();
        h.call("replay_step", json!({ "bars": 3 })).await;
        let mut bars = vec![
            bar_at(anonymize, 4),
            bar_at(anonymize, -501),
            bar_at(anonymize, 40),
        ];
        if !anonymize {
            bars.push(json!(START + H / 2));
        }
        for bar in bars {
            for kind in ["trend", "zone"] {
                let args = scaled(
                    anonymize,
                    json!({ "kind": kind, "from": { "bar": bar_at(anonymize, 1), "price": level(&st, 990) },
                            "to": { "bar": bar, "price": level(&st, 1010) } }),
                );
                let e = h.fail("replay_draw", args).await;
                assert_eq!(e, "a bar must be one of the revealed bars", "{kind} {bar}");
            }
        }
        // Bar 3, the current one, is revealed.
        h.call(
            "replay_draw",
            draw_span(
                anonymize,
                "trend",
                (1, level(&st, 990)),
                (3, level(&st, 1010)),
            ),
        )
        .await;
    }
}

/// Neither a price out of range nor a bar off the revealed ones gets an answer that depends
/// on the reference price, for any kind of drawing.
#[tokio::test]
async fn a_drawing_price_out_of_range_gets_one_answer_whatever_the_price() {
    let prices = ["0", "0.0000", "100000.0001", "123456789.5", "999999999999"];
    let bars = [4, 1_000_001, -1_000_001, i64::MAX, i64::MIN];
    let mut runs = Vec::new();
    for d in [1, 122_886] {
        let h = harness(divided(history(40), d), now_after(40)).await;
        h.begin(true).await;
        h.call("replay_step", json!({ "bars": 3 })).await;
        let mut answers = Vec::new();
        for p in prices {
            answers.push(
                h.raw("replay_draw", json!({ "kind": "level", "price": p }))
                    .await,
            );
            for kind in ["trend", "zone"] {
                let from = json!({ "kind": kind, "from": { "bar": 1, "price": p }, "to": { "bar": 2, "price": "100" } });
                let to = json!({ "kind": kind, "from": { "bar": 1, "price": "90" }, "to": { "bar": 2, "price": p } });
                answers.push(h.raw("replay_draw", from).await);
                answers.push(h.raw("replay_draw", to).await);
            }
        }
        for b in bars {
            for kind in ["trend", "zone"] {
                let args = json!({ "kind": kind, "from": { "bar": 1, "price": "90" }, "to": { "bar": b, "price": "110" } });
                answers.push(h.raw("replay_draw", args).await);
            }
        }
        runs.push(answers);
    }
    assert_eq!(runs[0], runs[1]);
    for (failed, text) in &runs[0] {
        assert!(*failed, "{text}");
        assert!(
            text == "a level must be between 0.0001 and 100000.0000"
                || text == "a bar must be one of the revealed bars",
            "{text}"
        );
    }
}

#[tokio::test]
async fn mark_validation_says_what_to_fix() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(true).await["state"].clone();
    let cases = [
        (
            json!({ "kind": "level", "price": "99", "from": { "bar": 0, "price": "99" } }),
            "a level takes a price, and no from, to or extend",
        ),
        (
            json!({ "kind": "level", "price": "99", "extend": false }),
            "a level takes a price, and no from, to or extend",
        ),
        (
            json!({ "kind": "level" }),
            "a level takes a price, and no from, to or extend",
        ),
        (
            json!({ "kind": "trend", "price": "99" }),
            "a trend takes from and to, and no price",
        ),
        (
            json!({ "kind": "zone", "from": { "bar": 0, "price": "99" } }),
            "a zone takes from and to, and no price",
        ),
        (
            json!({ "kind": "level", "price": "99", "priceScale": 2 }),
            "priceScale is not used in an anonymized session: prices are index values",
        ),
        (
            json!({ "kind": "level", "price": 9900 }),
            "price must be an index value as a string, like \"98.5000\", in an anonymized session",
        ),
        (
            json!({ "kind": "level", "price": "99.12345" }),
            "price must be an index value with at most 4 decimals, like \"98.5000\", not \"99.12345\"",
        ),
    ];
    for (args, want) in cases {
        assert_eq!(h.fail("replay_draw", args.clone()).await, want, "{args}");
    }
    let e = h
        .fail("replay_draw", json!({ "kind": "circle", "price": "99" }))
        .await;
    assert_contains(&e, "unknown variant `circle`");
    let e = h
        .fail("replay_note", json!({ "text": "x", "bar": 1 }))
        .await;
    assert_contains(&e, "unknown field `bar`");
    let _ = st;
    // Plain: ticks with the pair's scale.
    let h = harness(history(40), now_after(40)).await;
    h.begin(false).await;
    let e = h
        .fail(
            "replay_draw",
            json!({ "kind": "level", "price": 6_000_000 }),
        )
        .await;
    assert_eq!(e, "priceScale is required with ticks: the pair's is 2");
    let e = h
        .fail(
            "replay_draw",
            json!({ "kind": "level", "price": "99", "priceScale": 2 }),
        )
        .await;
    assert_eq!(e, "price must be integer ticks at the pair's priceScale 2");
}

/// Every refusal of the marks' own rules reaches the agent in full, the same in both modes
/// (none of them carries a price or a time).
#[tokio::test]
async fn mark_refusals_are_anonymized() {
    let mut texts = Vec::new();
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        let st = h.begin(anonymize).await["state"].clone();
        h.call("replay_step", json!({ "bars": 3 })).await;
        let mut got = Vec::new();
        for i in 0..30 {
            h.call("replay_draw", draw_level(anonymize, level(&st, 900 + i)))
                .await;
        }
        got.push(
            h.fail("replay_draw", draw_level(anonymize, level(&st, 950)))
                .await,
        );
        h.call("replay_erase", json!({ "id": "d30" })).await;
        for _ in 0..5 {
            h.call("replay_indicator_on", json!({ "module": "builtin.sma" }))
                .await;
        }
        got.push(
            h.fail("replay_indicator_on", json!({ "module": "builtin.sma" }))
                .await,
        );
        got.push(h.fail("replay_erase", json!({ "id": "d99" })).await);
        got.push(h.fail("replay_erase", json!({ "id": "d30" })).await);
        got.push(h.fail("replay_indicator_off", json!({ "id": "i9" })).await);
        got.push(
            h.fail(
                "replay_draw",
                draw_span(
                    anonymize,
                    "trend",
                    (2, level(&st, 990)),
                    (2, level(&st, 1010)),
                ),
            )
            .await,
        );
        got.push(
            h.fail(
                "replay_draw",
                draw_span(
                    anonymize,
                    "zone",
                    (1, level(&st, 990)),
                    (2, level(&st, 990)),
                ),
            )
            .await,
        );
        got.push(
            h.fail("replay_note", json!({ "text": "x".repeat(501) }))
                .await,
        );
        got.push(h.fail("replay_note", json!({ "text": "" })).await);
        let mut long = draw_level(anonymize, level(&st, 950));
        long["label"] = json!("y".repeat(41));
        got.push(h.fail("replay_draw", long).await);
        got.push(
            h.fail("replay_indicator_on", json!({ "module": "builtin.nope" }))
                .await,
        );
        got.push(
            h.fail(
                "replay_indicator_on",
                json!({ "module": "builtin.ema", "params": { "period": 0 } }),
            )
            .await,
        );
        got.push(
            h.fail(
                "replay_indicator_on",
                json!({ "module": "builtin.ema", "params": { "nope": 1 } }),
            )
            .await,
        );
        got.push(
            h.fail(
                "replay_step",
                json!({ "until": { "touch": { "drawing": "d30" } } }),
            )
            .await,
        );
        texts.push(got);
    }
    let want = [
        "at most 30 drawings at a time; erase one first",
        "at most 5 indicators at a time; switch one off first",
        "no drawing d99 to erase",
        "no drawing d30 to erase",
        "no indicator i9 to switch off",
        "a trend line needs two points at different times",
        "a zone needs two different prices",
        "a note needs 1 to 500 bytes of text, not 501",
        "a note needs 1 to 500 bytes of text, not 0",
        "a label needs 1 to 40 bytes, not 41",
        "no indicator \"builtin.nope\"; available: builtin.sma, builtin.ema, builtin.bollinger, builtin.rsi, builtin.macd, builtin.setups, builtin.vwap, builtin.atr, builtin.stoch, builtin.volume_ma",
        "parameter \"period\" of builtin.ema: the integer 0 does not fit an integer in 1..=1000",
        "builtin.ema has no parameter \"nope\"; its parameters are: period, source",
        "drawing d30 does not exist",
    ];
    assert_eq!(texts[0], want);
    assert_eq!(texts[1], want);
}

#[tokio::test]
async fn until_touch_takes_a_session_drawing() {
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        h.begin(anonymize).await;
        // The owner's hline-1 at the same price as the agent's d1: they stop on one bar.
        let levels = h.call("replay_status", json!({ "lastBars": 1 })).await["levels"].clone();
        let hline = levels
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == "hline-1")
            .unwrap()["level"]
            .clone();
        h.call("replay_draw", draw_level(anonymize, hline.clone()))
            .await;
        let until = |d: &str| json!({ "bars": 40, "until": { "touch": { "drawing": d } } });
        let mine = h.call("replay_step", until("d1")).await;
        assert_eq!(mine["stopped"], "candidate", "{mine}");
        assert_eq!(mine["candidate"]["drawing"], "d1");
        assert_eq!(mine["candidate"]["level"], hline);
        h.call("replay_end", json!({})).await;
        h.begin(anonymize).await;
        let owners = h.call("replay_step", until("hline-1")).await;
        assert_eq!(owners["candidate"]["bar"], mine["candidate"]["bar"]);
    }
}

#[tokio::test]
async fn a_mark_that_stood_but_failed_to_publish_says_so() {
    let stands = "; the change stands, and replay_status shows where the session is";
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        let st = h.begin(anonymize).await["state"].clone();
        refuse_agent_rows(&h);
        let calls = [
            ("replay_draw", draw_level(anonymize, level(&st, 990))),
            ("replay_note", json!({ "text": "waiting for a pullback" })),
            ("replay_indicator_on", json!({ "module": "builtin.ema" })),
            ("replay_indicator_off", json!({ "id": "i1" })),
            ("replay_erase", json!({ "id": "d1" })),
        ];
        for (name, args) in calls {
            let e = h.fail(name, args).await;
            assert!(e.ends_with(stands), "{name}: {e}");
            assert_eq!(anonymize, !e.contains("BTCUSDT"), "{e}");
        }
        let marks =
            h.call("replay_status", json!({ "lastBars": 1 })).await["state"]["marks"].clone();
        assert_eq!(marks, json!({ "drawings": 0, "notes": 1, "indicators": 0 }));
    }
}

#[tokio::test]
async fn saved_file_with_marks_is_version_3_and_run_replay_gives_equal_stats() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(true).await["state"].clone();
    h.call("replay_draw", draw_level(true, level(&st, 990)))
        .await;
    h.call("replay_note", json!({ "text": "buying the support" }))
        .await;
    h.call("replay_indicator_on", json!({ "module": "builtin.ema" }))
        .await;
    h.call("replay_open_trade", open_args(&st, "buy", 995, 1003))
        .await;
    h.call("replay_step", json!({ "bars": 20 })).await;
    let now = h.call("replay_status", json!({ "lastBars": 1 })).await["state"].clone();
    if now["openTrade"].is_object() {
        h.call("replay_close_trade", json!({})).await;
    }
    let path = h.dir.path().join("marks.replay");
    h.call("replay_save", json!({ "path": path.to_str().unwrap() }))
        .await;
    let ended = h.call("replay_end", json!({})).await;
    let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(file["version"], 3);
    assert_eq!(file["marks"].as_array().unwrap().len(), 3);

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
}

#[tokio::test]
async fn preset_session_marks_never_name_the_pair() {
    let candles = history(40);
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(candles.clone(), now_after(40), Some(p)).await;
    let st = h.call("replay_begin", json!({})).await["state"].clone();
    let mut seen = Vec::new();
    for t in h.client.list_all_tools().await.unwrap() {
        seen.push(t.description.clone().unwrap_or_default().to_string());
        seen.push(Value::Object((*t.input_schema).clone()).to_string());
    }
    seen.push(h.client.peer_info().unwrap().instructions.clone().unwrap());
    h.call("replay_step", json!({ "bars": 3 })).await;
    let mut lv = draw_level(true, level(&st, 990));
    lv["label"] = json!("support");
    let calls = [
        ("replay_indicators", json!({})),
        ("replay_draw", lv),
        (
            "replay_draw",
            draw_span(true, "trend", (1, level(&st, 995)), (3, level(&st, 1001))),
        ),
        (
            "replay_draw",
            draw_span(true, "zone", (-2, level(&st, 980)), (2, level(&st, 1010))),
        ),
        ("replay_erase", json!({ "id": "d2" })),
        ("replay_erase", json!({ "id": "d2" })),
        ("replay_note", json!({ "text": "range" })),
        (
            "replay_indicator_on",
            json!({ "module": "builtin.ema", "params": { "period": 5 } }),
        ),
        ("replay_status", json!({ "lastBars": 10 })),
        (
            "replay_step",
            json!({ "bars": 5, "until": { "touch": { "drawing": "d1" } } }),
        ),
        ("replay_indicator_off", json!({ "id": "i1" })),
        (
            "replay_draw",
            draw_span(true, "trend", (1, level(&st, 995)), (90, level(&st, 1001))),
        ),
        ("replay_status", json!({ "newOnly": true })),
    ];
    for (name, args) in calls {
        seen.push(without_labels(&h.raw(name, args).await.1));
    }
    for text in &seen {
        assert_hidden(text, &candles);
    }
    assert_contains(&seen.join("\n"), "\"drawings\":[{");
}

// ---- A higher timeframe in replay_status ----

#[tokio::test]
async fn a_partial_higher_bar_never_shows_its_future() {
    let candles = history(40);
    let h = harness(candles.clone(), now_after(40)).await;
    h.begin(false).await;
    h.call("replay_step", json!({ "bars": 6 })).await;
    let st = h
        .call("replay_status", json!({ "timeframe": "4h", "lastBars": 2 }))
        .await;
    let cut = st["state"]["cut"].as_i64().unwrap();
    let four = 4 * H;
    let opens = (cut - 1).div_euclid(four) * four;
    assert!(cut - opens < four, "the cut is inside a 4h bar");
    let inside: Vec<&Candle> = candles
        .iter()
        .filter(|c| c.open_time >= opens && c.open_time < cut)
        .collect();
    assert!(!inside.is_empty() && inside.len() < 4, "{}", inside.len());
    let last = &st["bars"][1];
    assert_eq!(last["partial"], true);
    assert!(st["bars"][0].get("partial").is_none());
    assert_eq!(last["label"], json!(iso(opens)));
    assert_eq!(last["open"], price(inside[0].open));
    assert_eq!(
        last["high"],
        price(inside.iter().map(|c| c.high).max().unwrap())
    );
    assert_eq!(
        last["low"],
        price(inside.iter().map(|c| c.low).min().unwrap())
    );
    assert_eq!(last["close"], price(inside.last().unwrap().close));
    let volume: i64 = inside.iter().map(|c| c.volume).sum();
    assert_eq!(last["volume"], format_scaled(volume, 5));
    // The whole 4h bar, which the exchange has, is not what the status shows.
    let whole: Vec<&Candle> = candles
        .iter()
        .filter(|c| c.open_time >= opens && c.open_time < opens + four)
        .collect();
    assert_eq!(whole.len(), 4);
    assert_ne!(
        last["volume"],
        format_scaled(whole.iter().map(|c| c.volume).sum(), 5)
    );
}

#[tokio::test]
async fn a_timeframe_that_does_not_build_from_the_base_is_refused() {
    let h = harness(history(40), now_after(40)).await;
    h.begin(false).await;
    let e = h.fail("replay_status", json!({ "timeframe": "30m" })).await;
    assert_eq!(
        e,
        "the replay steps 1h candles, so 30m candles cannot be built from them; re-base it to 30m first"
    );
    let e = h.fail("replay_status", json!({ "timeframe": "3d" })).await;
    assert_eq!(e, "3d candles cannot be built from 1h candles");
    h.call("replay_end", json!({})).await;
    h.begin(true).await;
    for tf in ["30m", "1m", "3d"] {
        let e = h.fail("replay_status", json!({ "timeframe": tf })).await;
        assert_eq!(
            e, "this timeframe cannot be built from the session's bars",
            "{tf}"
        );
    }
    let e = h.fail("replay_status", json!({ "timeframe": "2m" })).await;
    assert_contains(&e, "unknown timeframe \"2m\"");
    h.call("replay_status", json!({ "timeframe": "1h" })).await;
}

#[tokio::test]
async fn higher_timeframe_labels_use_base_bar_numbers() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(true).await["state"].clone();
    h.call("replay_step", json!({ "bars": 9 })).await;
    let base = h.call("replay_status", json!({ "lastBars": 30 })).await;
    let four = h
        .call("replay_status", json!({ "timeframe": "4h", "lastBars": 3 }))
        .await;
    let labels: Vec<String> = base["bars"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["label"].as_str().unwrap().to_owned())
        .collect();
    for b in four["bars"].as_array().unwrap() {
        let label = b["label"].as_str().unwrap();
        // The higher bar is labelled as the base bar it opens with.
        assert!(
            labels.iter().any(|l| l == label),
            "{label} not among {labels:?}"
        );
        let n: i64 = label["bar ".len()..label.find(',').unwrap()]
            .parse()
            .unwrap();
        // The number goes straight into replay_draw.
        let args = json!({ "kind": "trend", "from": { "bar": n, "price": level(&st, 990) },
                           "to": { "bar": 9, "price": level(&st, 1010) } });
        if n != 9 {
            h.call("replay_draw", args).await;
        }
    }
    let last = four["bars"][2]["label"].as_str().unwrap();
    assert!(
        last.ends_with(":00 UTC") && last.starts_with("bar "),
        "{last}"
    );
}

#[tokio::test]
async fn new_only_is_tracked_per_timeframe() {
    let h = harness(history(80), now_after(80)).await;
    h.begin(true).await;
    h.call("replay_status", json!({ "lastBars": 1 })).await;
    let before = h
        .call("replay_status", json!({ "timeframe": "4h", "lastBars": 1 }))
        .await;
    let forming = before["bars"][0]["label"].clone();
    assert_eq!(
        before["bars"][0]["partial"], true,
        "bar 0 is inside a 4h bar"
    );
    h.call("replay_step", json!({ "bars": 8 })).await;
    let base = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(base["bars"].as_array().unwrap().len(), 8);
    let four = h
        .call(
            "replay_status",
            json!({ "timeframe": "4h", "newOnly": true }),
        )
        .await;
    let bars = four["bars"].as_array().unwrap();
    // The 4h bar that was forming shows again, completed, then the new ones.
    assert_eq!(bars[0]["label"], forming);
    assert!(bars[0].get("partial").is_none());
    assert_eq!(bars.len(), 3, "{four}");
    // Each timeframe remembers its own look.
    let none = h.call("replay_status", json!({ "newOnly": true })).await;
    assert_eq!(none["bars"], json!([]));
    let again = h
        .call(
            "replay_status",
            json!({ "timeframe": "4h", "newOnly": true }),
        )
        .await;
    let n = again["bars"].as_array().unwrap().len();
    assert_eq!(n, usize::from(bars[2].get("partial").is_some()));
}

/// A label is the agent's own text: one naming the pair gets the same kind of answer as any
/// other, so labels cannot be used to test a guess of the pair.
#[tokio::test]
async fn a_label_naming_the_pair_gets_an_ordinary_answer() {
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    h.call("replay_begin", json!({})).await;
    let shape = |v: &Value| -> Vec<String> {
        let mut keys: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
        keys.extend(v["drawing"].as_object().unwrap().keys().cloned());
        keys
    };
    let neutral = h
        .call(
            "replay_draw",
            json!({ "kind": "level", "price": "100", "label": "support" }),
        )
        .await;
    for label in ["BTCUSDT", "btc", "BTCUSDT ETHUSDT SOLUSDT BTC ETH xyz12345"] {
        assert!(label.len() <= 40);
        let got = h
            .call(
                "replay_draw",
                json!({ "kind": "level", "price": "100", "label": label }),
            )
            .await;
        assert_eq!(shape(&got), shape(&neutral), "{label}");
        assert_eq!(got["drawing"]["label"], label);
        // Later answers that show it still answer.
        let st = h.call("replay_status", json!({ "lastBars": 2 })).await;
        assert_contains(&st["drawings"].to_string(), label);
        h.call("replay_step", json!({})).await;
        let id = got["id"].as_str().unwrap().to_owned();
        let left = h.call("replay_erase", json!({ "id": id })).await;
        assert_eq!(
            left["drawings"].as_array().unwrap().len(),
            1,
            "the neutral one is left"
        );
    }
}

/// The same for a save path that names the pair.
#[tokio::test]
async fn a_save_path_naming_the_pair_gets_an_ordinary_answer() {
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    h.call("replay_begin", json!({})).await;
    for name in ["plain.replay", "BTCUSDT-guess.replay", "btc.replay"] {
        let path = h.dir.path().join(name);
        let got = h
            .call("replay_save", json!({ "path": path.to_str().unwrap() }))
            .await;
        assert_eq!(got, json!({ "path": path.to_str().unwrap() }));
    }
}

/// Whether a zone is taken never depends on the reference price: equal index prices are
/// refused in every session, and different ones that round to one tick are kept a tick apart.
#[tokio::test]
async fn a_thin_zone_is_taken_whatever_the_price() {
    let mut runs = Vec::new();
    for d in [1, 122_886] {
        let h = harness(divided(history(40), d), now_after(40)).await;
        h.begin(true).await;
        h.call("replay_step", json!({ "bars": 3 })).await;
        let thin = json!({ "kind": "zone", "from": { "bar": 1, "price": "100.0000" },
                           "to": { "bar": 2, "price": "100.0001" } });
        let got = h.call("replay_draw", thin).await;
        let (a, b) = (
            &got["drawing"]["from"]["price"],
            &got["drawing"]["to"]["price"],
        );
        assert_ne!(a, b, "{got}");
        assert!(
            a.as_str().unwrap() < b.as_str().unwrap(),
            "in the order given: {got}"
        );
        let down = json!({ "kind": "zone", "from": { "bar": 1, "price": "100.0001" },
                           "to": { "bar": 2, "price": "100.0000" } });
        let got_down = h.call("replay_draw", down).await;
        let (c, e) = (
            &got_down["drawing"]["from"]["price"],
            &got_down["drawing"]["to"]["price"],
        );
        let num = |v: &Value| v.as_str().unwrap().parse::<f64>().unwrap();
        assert!(num(c) > num(e), "in the order given: {got_down}");
        let flat = json!({ "kind": "zone", "from": { "bar": 1, "price": "100.0000" },
                           "to": { "bar": 2, "price": "100" } });
        let e = h.fail("replay_draw", flat).await;
        let keys: Vec<String> = got["drawing"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        runs.push((keys, e));
    }
    assert_eq!(runs[0], runs[1]);
    assert_eq!(runs[0].1, "a zone needs two different prices");
}

/// A session indicator that fails to compute does not fail the status: it is listed with a
/// notice and adds nothing to the bars.
#[tokio::test]
async fn a_failing_session_indicator_does_not_fail_the_status() {
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../indicators/target/wasm32-wasip2/release/testguest_loop_forever.wasm");
    let bytes = std::fs::read(&wasm).expect("build the test guests first (AGENTS.md)");
    for anonymize in [false, true] {
        let h = harness(history(40), now_after(40)).await;
        h.engine.install_indicator(bytes.clone()).await.unwrap();
        h.begin(anonymize).await;
        // It spins with `spin` on until its fuel runs out: it installs, then never computes.
        let spin = json!({ "module": "test.loop", "params": { "spin": true } });
        h.call("replay_indicator_on", spin.clone()).await;
        h.call("replay_indicator_on", json!({ "module": "builtin.ema" }))
            .await;
        let st = h.call("replay_status", json!({ "lastBars": 3 })).await;
        assert_eq!(
            st["activeIndicators"][0]["error"],
            "this indicator could not be computed; switch it off with replay_indicator_off"
        );
        assert!(st["activeIndicators"][1].get("error").is_none());
        for b in st["bars"].as_array().unwrap() {
            assert!(b["ind"].get("i1").is_none(), "{b}");
            assert!(b["ind"]["i2"]["ema"].is_f64());
        }
        // An indicator asked for in this call still fails it.
        let e = h
            .fail("replay_status", json!({ "indicators": [spin] }))
            .await;
        assert!(!e.is_empty());
        h.call("replay_indicator_off", json!({ "id": "i1" })).await;
        let st = h.call("replay_status", json!({ "lastBars": 1 })).await;
        assert_eq!(st["activeIndicators"].as_array().unwrap().len(), 1);
    }
}

/// Calendar-month bars show month lengths, which with the weekdays of the labels date the
/// span: an anonymized session neither steps nor shows them.
#[tokio::test]
async fn an_anonymized_session_has_no_monthly_bars() {
    let h = harness(history(40), now_after(40)).await;
    let e = h
        .fail(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1M", "start": START }),
        )
        .await;
    assert_eq!(
        e,
        "an anonymized session cannot step monthly bars; use --no-anonymize or a shorter timeframe"
    );
    h.begin(true).await;
    let e = h.fail("replay_status", json!({ "timeframe": "1M" })).await;
    assert_eq!(e, "this timeframe cannot be built from the session's bars");
    // A week is a fixed length: an anonymized session shows it.
    let week = h
        .call("replay_status", json!({ "timeframe": "1w", "lastBars": 2 }))
        .await;
    assert!(!week["bars"].as_array().unwrap().is_empty());
    h.call("replay_end", json!({})).await;
    h.begin(false).await;
    let st = h
        .call("replay_status", json!({ "timeframe": "1M", "lastBars": 2 }))
        .await;
    // The month the history starts inside is left out; the next one is forming.
    assert_eq!(st["bars"].as_array().unwrap().len(), 1);

    let p = Preset::parse("binance/BTCUSDT", "1M", &START.to_string(), true, false).unwrap();
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    let e = h.fail("replay_begin", json!({})).await;
    assert_eq!(
        e,
        "the preset session cannot start: an anonymized session cannot step monthly bars"
    );
}

#[tokio::test]
async fn draw_refuses_an_empty_label_and_a_wrong_scale_and_never_reuses_an_id() {
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(false).await["state"].clone();
    let mut empty = draw_level(false, level(&st, 990));
    empty["label"] = json!("");
    assert_eq!(
        h.fail("replay_draw", empty).await,
        "a label needs 1 to 40 bytes, not 0"
    );
    let mut wrong = draw_level(false, level(&st, 990));
    wrong["priceScale"] = json!(3);
    assert_eq!(
        h.fail("replay_draw", wrong).await,
        "priceScale must be 2, the price scale of binance/BTCUSDT (prices are ticks at it), not 3"
    );
    for want in ["d1", "d2", "d3"] {
        let got = h
            .call("replay_draw", draw_level(false, level(&st, 990)))
            .await;
        assert_eq!(got["id"], want);
    }
    h.call("replay_erase", json!({ "id": "d3" })).await;
    let got = h
        .call("replay_draw", draw_level(false, level(&st, 990)))
        .await;
    assert_eq!(got["id"], "d4", "an erased id is not given again");
    // A tick price out of range on a point is a price refusal, not a bar refusal.
    let far = draw_span(
        false,
        "trend",
        (0, json!(9_007_199_254_740_992_i64)),
        (0, json!(1)),
    );
    assert_eq!(
        h.fail("replay_draw", far).await,
        "price 9007199254740992 is outside ±(2^53 - 1)"
    );
}

/// The forming higher bar of an anonymized session is the index of the revealed base bars
/// only; after catching up the last higher bar still holds the revealed bars only.
#[tokio::test]
async fn a_partial_higher_bar_never_shows_its_future_anonymized_or_after_catching_up() {
    let candles = history(40);
    let h = harness(candles.clone(), now_after(40)).await;
    h.begin(true).await;
    h.call("replay_step", json!({ "bars": 7 })).await;
    let four = h
        .call("replay_status", json!({ "timeframe": "4h", "lastBars": 1 }))
        .await;
    let base = h.call("replay_status", json!({ "lastBars": 4 })).await;
    let last = &four["bars"][0];
    assert_eq!(last["partial"], true);
    // The base bars from the one the 4h bar opens with to the cut.
    let all = base["bars"].as_array().unwrap();
    let from = all
        .iter()
        .position(|b| b["label"] == last["label"])
        .unwrap();
    let inside: Vec<&Value> = all[from..].iter().collect();
    assert_eq!(
        inside.len(),
        2,
        "bars 6 and 7 of the 4h bar opening at 04:00"
    );
    let pick = |f: &str| {
        inside
            .iter()
            .map(|b| b[f].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let num = |x: &String| x.parse::<f64>().unwrap();
    let max = pick("high")
        .into_iter()
        .max_by(|a, b| num(a).total_cmp(&num(b)))
        .unwrap();
    let min = pick("low")
        .into_iter()
        .min_by(|a, b| num(a).total_cmp(&num(b)))
        .unwrap();
    assert_eq!(last["open"], inside[0]["open"]);
    assert_eq!(last["high"], json!(max));
    assert_eq!(last["low"], json!(min));
    assert_eq!(last["close"], inside.last().unwrap()["close"]);

    // Plain, caught up at bar 40: the last 4h bar holds bars up to 40 only.
    let more = history(80);
    let h = harness(more.clone(), now_after(80)).await;
    h.clock
        .store(now_after(40), std::sync::atomic::Ordering::SeqCst);
    h.begin(false).await;
    let stepped = h.call("replay_step", json!({ "bars": 5000 })).await;
    assert_eq!(stepped["stopped"], "caughtUp", "{stepped}");
    let st = h
        .call("replay_status", json!({ "timeframe": "4h", "lastBars": 1 }))
        .await;
    let cut = st["state"]["cut"].as_i64().unwrap();
    let opens = (cut - 1).div_euclid(4 * H) * 4 * H;
    let inside: Vec<&Candle> = more
        .iter()
        .filter(|c| c.open_time >= opens && c.open_time < cut)
        .collect();
    let bar = &st["bars"][0];
    assert_eq!(
        bar["high"],
        price(inside.iter().map(|c| c.high).max().unwrap())
    );
    assert_eq!(bar["close"], price(inside.last().unwrap().close));
    assert_eq!(
        bar["volume"],
        format_scaled(inside.iter().map(|c| c.volume).sum::<i64>(), 5)
    );
}

/// A bar number far from the start is refused with the bar text before it becomes a time,
/// so where the refusal changes says nothing about the session's start.
#[tokio::test]
async fn a_huge_bar_number_gets_the_bar_refusal_whatever_the_start() {
    let ladder: Vec<i64> = [
        1_000_000,
        1_000_001,
        200_000_000_000,
        1_000_000_000_000_000,
        i64::MAX,
    ]
    .iter()
    .flat_map(|&n: &i64| [n, -n])
    .chain([i64::MIN])
    .collect();
    let mut runs = Vec::new();
    for start in [START, START + 10 * H] {
        let h = harness(history(40), now_after(40)).await;
        h.call(
            "replay_begin",
            json!({ "symbol": "BTCUSDT", "base": "1h", "start": start }),
        )
        .await;
        h.call("replay_step", json!({ "bars": 3 })).await;
        let mut answers = Vec::new();
        for &n in &ladder {
            for kind in ["trend", "zone"] {
                let args = json!({ "kind": kind, "from": { "bar": 1, "price": "99" },
                                   "to": { "bar": n, "price": "101" } });
                answers.push(h.raw("replay_draw", args).await);
            }
        }
        runs.push(answers);
    }
    assert_eq!(runs[0], runs[1]);
    for (failed, text) in &runs[0] {
        assert!(*failed);
        assert_eq!(text, "a bar must be one of the revealed bars");
    }
    // The same ladder as times in a plain session.
    let h = harness(history(40), now_after(40)).await;
    let st = h.begin(false).await["state"].clone();
    for &t in &ladder {
        for kind in ["trend", "zone"] {
            let args = scaled(
                false,
                json!({ "kind": kind, "from": { "bar": START, "price": level(&st, 990) },
                        "to": { "bar": t, "price": level(&st, 1010) } }),
            );
            let e = h.fail("replay_draw", args).await;
            assert_eq!(e, "a bar must be one of the revealed bars", "{t}");
        }
    }
}

/// At a reference of a few ticks, index prices far below it round to tick 0; a zone between
/// two of them still gets two positive edges, in the order given.
#[tokio::test]
async fn a_thin_zone_at_a_tiny_reference_keeps_positive_edges() {
    let h = harness(divided(history(40), 1_000_000), now_after(40)).await;
    h.begin(true).await;
    h.call("replay_step", json!({ "bars": 3 })).await;
    for (from, to) in [("0.0002", "0.0001"), ("0.0001", "0.0002")] {
        let args = json!({ "kind": "zone", "from": { "bar": 1, "price": from },
                           "to": { "bar": 2, "price": to } });
        let got = h.call("replay_draw", args).await;
        let a: f64 = got["drawing"]["from"]["price"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let b: f64 = got["drawing"]["to"]["price"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(a > 0.0 && b > 0.0, "{got}");
        assert_eq!(from < to, a < b, "{got}");
    }
}

/// A module id is the owner's own data, picked by the agent from replay_indicators: one that
/// names the pair is echoed back without the answer being withheld, so it is no test of a
/// guess either.
#[tokio::test]
async fn a_module_id_naming_the_pair_gets_ordinary_answers() {
    let wasm = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../indicators/target/wasm32-wasip2/release/testguest_markers.wasm");
    let bytes = std::fs::read(&wasm).expect("build the test guests first (AGENTS.md)");
    // The markers guest under an id of the same length that holds the symbol.
    let (from, to) = (b"test.markers", b"btcusdt.mark");
    let at = bytes.windows(from.len()).position(|w| w == from).unwrap();
    let mut named = bytes.clone();
    named[at..at + to.len()].copy_from_slice(to);
    assert!(
        named.windows(from.len()).all(|w| w != from),
        "the id appears once"
    );
    let p = preset("binance/BTCUSDT", START, true, false);
    let h = preset_harness(history(40), now_after(40), Some(p)).await;
    h.engine.install_indicator(named).await.unwrap();
    h.call("replay_begin", json!({})).await;
    let list = h.call("replay_indicators", json!({})).await;
    assert_contains(&list.to_string(), "btcusdt.mark");
    let module = json!({ "module": "btcusdt.mark" });
    let on = h.call("replay_indicator_on", module.clone()).await;
    assert_eq!(on["active"][0]["module"], "btcusdt.mark");
    h.call("replay_step", json!({ "bars": 2 })).await;
    let st = h.call("replay_status", json!({ "lastBars": 3 })).await;
    assert_eq!(st["activeIndicators"][0]["module"], "btcusdt.mark");
    let ema = json!({ "module": "builtin.ema", "params": { "period": 5 } });
    let st = h
        .call(
            "replay_status",
            json!({ "lastBars": 3, "indicators": [module, ema] }),
        )
        .await;
    assert_eq!(st["indicators"][0]["module"], "btcusdt.mark");
    assert!(st["bars"][2]["ind"]["builtin.ema"]["ema"].is_f64());
    let off = h.call("replay_indicator_off", json!({ "id": "i1" })).await;
    assert_eq!(off, json!({ "active": [] }));
}

/// An agent's session plays at the legacy account (10 000, no fee), so its R is the price
/// move over the risk to the stop, exactly as before orders.
#[tokio::test]
async fn agent_session_has_no_fee() {
    let candles = history(40);
    let h = harness(candles.clone(), now_after(40)).await;
    let st = h.begin(false).await["state"].clone();
    h.call("replay_open_trade", open_args(&st, "buy", 900, 1100))
        .await;
    h.call("replay_step", json!({ "bars": 3 })).await;
    h.call("replay_close_trade", json!({})).await;
    let engine_state = h
        .engine
        .replay_state(sandchart_core::Timeframe::H1, 0, 0)
        .unwrap();
    assert_eq!(
        engine_state.account,
        sandchart_core::replay::legacy_account(2)
    );
    assert_eq!(engine_state.trades[0].fees, 0);
    let ended = h.call("replay_end", json!({})).await;
    let entry = candles[CONTEXT].close;
    let stop = entry * 900 / 1000;
    let exit = candles[CONTEXT + 3].close;
    let r = ended["trades"][0]["r"].as_f64().unwrap();
    let want = (exit - entry) as f64 / (entry - stop) as f64;
    assert!((r - want).abs() < 1e-9, "{r} vs {want}");
    // No money field reaches the agent.
    let text = ended.to_string();
    for field in ["fees", "pnl", "netPnl", "balance", "feePpm", "free"] {
        assert!(!text.contains(&format!("\"{field}\"")), "{field} in {text}");
    }
}
