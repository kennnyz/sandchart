//! Module state in the engine (ADR 0012) over fake providers that count every call: a
//! module that is off has no provider, no host in the gate, no live stream and no armed
//! alert, and its cached data stays.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use sandchart_core::alert::{Alert, AlertKind, Direction};
use sandchart_core::module::{Host, ModuleDef, Role, Scheme, Switch};
use sandchart_core::{Candle, Drawing, DrawingBody, Instrument, InstrumentId, Style, Timeframe};
use sandchart_data::net::HostGate;
use sandchart_data::{DayChange, LiveCandle, Provider, ProviderError};
use sandchart_engine::{AlertEvent, Engine, EngineError, ModulesChanged, ProviderBuilder};
use sandchart_store::Store;
use tokio::sync::mpsc;
use url::Url;

const M: i64 = 60_000;

const FEED: ModuleDef = ModuleDef {
    id: "feed",
    rev: 1,
    switch: Switch::DefaultOn,
    hosts: &[
        Host {
            scheme: Scheme::Https,
            name: "api.feed.test",
            port: 443,
            role: Role::Primary,
            purpose: "market_data",
        },
        Host {
            scheme: Scheme::Wss,
            name: "stream.feed.test",
            port: 443,
            role: Role::Primary,
            purpose: "market_data",
        },
    ],
    sources: &["feed"],
};

const EXTRA: ModuleDef = ModuleDef {
    id: "extra",
    rev: 1,
    switch: Switch::OptIn,
    hosts: &[Host {
        scheme: Scheme::Https,
        name: "api.extra.test",
        port: 443,
        role: Role::Primary,
        purpose: "market_data",
    }],
    sources: &["extra"],
};

const ALWAYS: ModuleDef = ModuleDef {
    id: "always",
    rev: 1,
    switch: Switch::Fixed,
    hosts: &[Host {
        scheme: Scheme::Https,
        name: "always.test",
        port: 443,
        role: Role::Primary,
        purpose: "update_check",
    }],
    sources: &[],
};

static REGISTRY: [&ModuleDef; 3] = [&FEED, &EXTRA, &ALWAYS];

type LiveItem = Result<LiveCandle, ProviderError>;

/// What every provider the builder made did, together.
#[derive(Default)]
struct World {
    /// The module ids the builder was asked for, in order.
    built: Mutex<Vec<String>>,
    /// Calls of `instruments`, `history` and `day_changes`.
    requests: AtomicUsize,
    /// Every stream ever opened, by symbol.
    streams: Mutex<HashMap<String, Vec<mpsc::UnboundedSender<LiveItem>>>>,
}

impl World {
    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn built(&self) -> Vec<String> {
        self.built.lock().unwrap().clone()
    }

    /// How many streams of `symbol` were ever opened and how many are still open.
    fn streams(&self, symbol: &str) -> (usize, usize) {
        let streams = self.streams.lock().unwrap();
        let all = streams.get(symbol).map_or(&[][..], Vec::as_slice);
        (all.len(), all.iter().filter(|tx| !tx.is_closed()).count())
    }

    fn send(&self, symbol: &str, candle: Candle) {
        for tx in self
            .streams
            .lock()
            .unwrap()
            .get(symbol)
            .into_iter()
            .flatten()
        {
            let _ = tx.send(Ok(LiveCandle {
                candle,
                closed: false,
            }));
        }
    }
}

struct FakeProvider {
    source: &'static str,
    world: Arc<World>,
}

#[async_trait]
impl Provider for FakeProvider {
    fn source(&self) -> &str {
        self.source
    }

    async fn instruments(&self) -> Result<Vec<Instrument>, ProviderError> {
        self.world.requests.fetch_add(1, Ordering::SeqCst);
        Ok(vec![inst(self.source, "BTCUSDT")])
    }

    async fn history(
        &self,
        _inst: &Instrument,
        _tf: Timeframe,
        _end_before: Option<i64>,
        _limit: u16,
    ) -> Result<Vec<Candle>, ProviderError> {
        self.world.requests.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    fn live(&self, inst: &Instrument, _tf: Timeframe) -> BoxStream<'static, LiveItem> {
        let (tx, rx) = mpsc::unbounded_channel();
        self.world
            .streams
            .lock()
            .unwrap()
            .entry(inst.id.symbol.clone())
            .or_default()
            .push(tx);
        futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|i| (i, rx)) })
            .boxed()
    }

    async fn day_changes(&self, insts: &[Instrument]) -> Result<Vec<DayChange>, ProviderError> {
        self.world.requests.fetch_add(1, Ordering::SeqCst);
        Ok(insts
            .iter()
            .map(|i| DayChange {
                id: i.id.clone(),
                last: 100,
                change_bp: 5,
            })
            .collect())
    }
}

fn builder(world: &Arc<World>) -> ProviderBuilder {
    let world = Arc::clone(world);
    Arc::new(move |id: &str, _gate: &Arc<HostGate>| {
        world.built.lock().unwrap().push(id.to_owned());
        let source = match id {
            "feed" => "feed",
            "extra" => "extra",
            _ => return Vec::new(),
        };
        vec![Arc::new(FakeProvider {
            source,
            world: Arc::clone(&world),
        }) as Arc<dyn Provider>]
    })
}

fn id(source: &str, symbol: &str) -> InstrumentId {
    InstrumentId {
        source: source.into(),
        symbol: symbol.into(),
    }
}

fn inst(source: &str, symbol: &str) -> Instrument {
    Instrument {
        id: id(source, symbol),
        base: symbol.into(),
        quote: "USDT".into(),
        price_scale: 2,
        qty_scale: 3,
    }
}

fn btc() -> InstrumentId {
    id("feed", "BTCUSDT")
}

fn bar(open_time: i64, close: i64) -> Candle {
    Candle {
        open_time,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1,
    }
}

struct Fixture {
    engine: Arc<Engine>,
    world: Arc<World>,
    dir: tempfile::TempDir,
}

impl Fixture {
    fn store(&self) -> Store {
        Store::open(&self.dir.path().join("sandchart.db")).unwrap()
    }

    fn open(&self) -> Engine {
        Engine::open_modules(self.dir.path(), None, &REGISTRY, builder(&self.world)).unwrap()
    }

    /// Whether the gate lets `url` through.
    fn allowed(&self, url: &str) -> bool {
        self.engine.gate().check(&Url::parse(url).unwrap()).is_ok()
    }

    async fn states(&self) -> Vec<(&'static str, bool)> {
        states(&self.engine).await
    }
}

async fn states(engine: &Engine) -> Vec<(&'static str, bool)> {
    engine
        .modules()
        .await
        .unwrap()
        .into_iter()
        .map(|m| (m.def.id, m.enabled))
        .collect()
}

/// An engine with the three modules, the instruments of `feed` synced and three cached
/// one-minute candles of BTCUSDT.
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let world = Arc::new(World::default());
    let engine =
        Arc::new(Engine::open_modules(dir.path(), None, &REGISTRY, builder(&world)).unwrap());
    engine.sync_instruments("feed").await.unwrap();
    let f = Fixture { engine, world, dir };
    f.store()
        .upsert_candles(
            &btc(),
            Timeframe::M1,
            &[bar(0, 100), bar(M, 101), bar(2 * M, 102)],
        )
        .unwrap();
    f
}

fn refused(result: Result<impl std::fmt::Debug, EngineError>) -> String {
    match result {
        Err(EngineError::Module(message)) => message,
        other => panic!("expected a refused module command, got {other:?}"),
    }
}

async fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..500 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting until {what}");
}

#[tokio::test]
async fn the_switches_decide_what_is_on_at_first() {
    let f = fixture().await;
    assert_eq!(
        f.states().await,
        [("feed", true), ("extra", false), ("always", true)]
    );
    assert_eq!(f.world.built(), ["feed", "always"]);
    assert!(f.allowed("https://api.feed.test/x"));
    assert!(f.allowed("wss://stream.feed.test/ws"));
    assert!(f.allowed("https://always.test/"));
    assert!(!f.allowed("https://api.extra.test/"));
    let modules = f.engine.modules().await.unwrap();
    assert_eq!(modules[0].candles, 3);
    assert_eq!(modules[1].candles, 0);
}

#[tokio::test]
async fn a_module_that_is_off_is_asked_nothing_and_serves_its_cache() {
    let f = fixture().await;
    f.engine.set_watchlist(&[btc()]).unwrap();
    let mut events = f.engine.module_events();
    f.engine.set_module_enabled("feed", false).await.unwrap();
    assert_eq!(events.try_recv().unwrap(), ModulesChanged);
    let before = f.world.requests();

    let page = f
        .engine
        .load_chart(&btc(), Timeframe::M1, None)
        .await
        .unwrap();
    assert_eq!(page.candles.len(), 3);
    assert_eq!(page.module_off, Some("feed"));
    assert!(page.warning.is_none());
    assert!(page.at_history_start);
    // A series with nothing cached is an empty page, not an error.
    let empty = f
        .engine
        .load_chart(&btc(), Timeframe::H1, None)
        .await
        .unwrap();
    assert!(empty.candles.is_empty());
    assert_eq!(empty.module_off, Some("feed"));

    let err = f.engine.sync_instruments("feed").await.unwrap_err();
    assert!(
        matches!(err, EngineError::ModuleOff { module: "feed" }),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        "the module \"feed\" is off; turn it on in the settings"
    );
    let err = f
        .engine
        .subscribe_live(&btc(), Timeframe::M1)
        .err()
        .expect("no stream of a module that is off");
    assert!(
        matches!(err, EngineError::ModuleOff { module: "feed" }),
        "{err:?}"
    );
    assert_eq!(f.engine.watchlist_quotes().await.unwrap(), vec![]);
    assert_eq!(f.engine.search("btc", 10).unwrap(), vec![]);

    assert_eq!(f.world.requests(), before, "a provider was asked");
    assert_eq!(f.world.streams("BTCUSDT"), (0, 0));
    assert!(!f.allowed("https://api.feed.test/x"));
    assert!(!f.allowed("wss://stream.feed.test/ws"));
    assert!(f.allowed("https://always.test/"));

    // The choice is in the file: the next start has the module off and builds nothing.
    assert!(
        f.store()
            .settings()
            .unwrap()
            .contains(&("module.feed.enabled".to_owned(), "false".to_owned()))
    );
    let built = f.world.built().len();
    let again = f.open();
    assert_eq!(
        states(&again).await,
        [("feed", false), ("extra", false), ("always", true)]
    );
    assert_eq!(f.world.built()[built..], ["always"]);

    // On again: a new provider, and requests go out.
    f.engine.set_module_enabled("feed", true).await.unwrap();
    assert_eq!(f.world.built().last().unwrap(), "feed");
    assert!(f.allowed("https://api.feed.test/x"));
    assert_eq!(f.engine.search("btc", 10).unwrap().len(), 1);
    let page = f
        .engine
        .load_chart(&btc(), Timeframe::M1, None)
        .await
        .unwrap();
    assert_eq!(page.module_off, None);
    assert!(f.world.requests() > before);
    assert_eq!(f.engine.watchlist_quotes().await.unwrap().len(), 1);
}

#[tokio::test]
async fn turning_a_module_off_ends_its_live_streams() {
    let f = fixture().await;
    let mut handle = f.engine.subscribe_live(&btc(), Timeframe::M1).unwrap();
    wait_until("the stream is open", || {
        f.world.streams("BTCUSDT") == (1, 1)
    })
    .await;
    f.world.send("BTCUSDT", bar(3 * M, 103));
    let event = tokio::time::timeout(Duration::from_secs(5), handle.receiver().recv())
        .await
        .unwrap();
    assert!(event.is_some());

    f.engine.set_module_enabled("feed", false).await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(5), handle.receiver().recv())
        .await
        .expect("the stream did not end");
    assert_eq!(end, None);
    // The provider's stream was dropped, which is what closes its connection.
    wait_until("the provider's stream is dropped", || {
        f.world.streams("BTCUSDT") == (1, 0)
    })
    .await;
}

fn price_alert(alert_id: &str, price: i64) -> Alert {
    Alert {
        id: alert_id.into(),
        instrument: btc(),
        price_scale: 2,
        kind: AlertKind::Price { price },
        direction: Direction::Cross,
        active: false,
        created_at: 0,
        triggered_at: None,
        triggered_price: None,
    }
}

#[tokio::test]
async fn alerts_of_a_module_that_is_off_wait_and_are_armed_again() {
    let f = fixture().await;
    let service = Arc::clone(&f.engine);
    tokio::spawn(async move { service.run_alerts().await });
    let mut events = f.engine.alert_events();
    f.engine.set_alert(price_alert("a1", 150)).await.unwrap();
    wait_until("the alert has its stream", || {
        f.world.streams("BTCUSDT") == (1, 1)
    })
    .await;

    f.engine.set_module_enabled("feed", false).await.unwrap();
    wait_until("the alert's stream is closed", || {
        f.world.streams("BTCUSDT") == (1, 0)
    })
    .await;
    // It keeps its state and nothing tries to open a stream for it.
    let stored = f.engine.alerts().await.unwrap();
    assert!(stored[0].active);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(f.world.streams("BTCUSDT"), (1, 0));
    let err = f
        .engine
        .set_alert(price_alert("a2", 160))
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "the module \"feed\" is off: turn it on in the settings to set an alert on its pairs"
    );

    f.engine.set_module_enabled("feed", true).await.unwrap();
    wait_until("the alert has a stream again", || {
        f.world.streams("BTCUSDT") == (2, 1)
    })
    .await;
    // It compares from the first new price on: 140 then 160 crosses 150.
    while events.try_recv().is_ok() {}
    f.world.send("BTCUSDT", bar(10 * M, 140));
    tokio::time::sleep(Duration::from_millis(50)).await;
    f.world.send("BTCUSDT", bar(10 * M, 160));
    let fired = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let AlertEvent::Fired(a) = events.recv().await.unwrap() {
                return a;
            }
        }
    })
    .await
    .expect("the alert did not fire");
    assert_eq!(fired.id, "a1");
}

#[tokio::test]
async fn clearing_needs_the_module_off_and_keeps_what_the_user_made() {
    let f = fixture().await;
    let drawing = Drawing {
        id: "d1".into(),
        instrument: btc(),
        price_scale: 2,
        body: DrawingBody::Hline { p: 100 },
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
    f.engine.save_drawing(drawing).await.unwrap();
    f.engine.set_watchlist(&[btc()]).unwrap();

    assert_eq!(
        refused(f.engine.clear_module_data("feed").await),
        "turn the module \"feed\" off before its data is cleared"
    );
    assert_eq!(f.engine.modules().await.unwrap()[0].candles, 3);

    f.engine.set_module_enabled("feed", false).await.unwrap();
    let mut events = f.engine.module_events();
    assert_eq!(f.engine.clear_module_data("feed").await.unwrap(), 3);
    assert_eq!(events.try_recv().unwrap(), ModulesChanged);
    assert_eq!(f.engine.modules().await.unwrap()[0].candles, 0);
    let page = f
        .engine
        .load_chart(&btc(), Timeframe::M1, None)
        .await
        .unwrap();
    assert!(page.candles.is_empty());
    assert_eq!(f.engine.drawings(&btc()).await.unwrap().len(), 1);
    assert_eq!(f.engine.watchlist().unwrap(), vec![btc()]);
    assert_eq!(
        refused(f.engine.clear_module_data("nope").await),
        "no module \"nope\""
    );
}

#[tokio::test]
async fn fixed_and_unknown_modules_are_refused_and_opt_in_requires_current_consent() {
    let f = fixture().await;
    assert_eq!(
        refused(f.engine.set_module_enabled("always", false).await),
        "the module \"always\" is always on"
    );
    assert_eq!(
        refused(f.engine.set_module_enabled("nope", true).await),
        "no module \"nope\""
    );
    assert!(f.allowed("https://always.test/"));

    for rev in [None, Some(0)] {
        assert_eq!(
            refused(
                f.engine
                    .set_module_enabled_with_consent("extra", true, rev)
                    .await
            ),
            "confirm the network hosts of module \"extra\" revision 1"
        );
        assert!(!f.allowed("https://api.extra.test/"));
        assert!(matches!(
            f.engine.sync_instruments("extra").await,
            Err(EngineError::ModuleOff { .. })
        ));
    }
    f.engine
        .set_module_enabled_with_consent("extra", true, Some(EXTRA.rev))
        .await
        .unwrap();
    assert_eq!(
        f.states().await,
        [("feed", true), ("extra", true), ("always", true)]
    );
    assert!(f.allowed("https://api.extra.test/"));
    assert_eq!(f.world.built(), ["feed", "always", "extra"]);
    assert_eq!(f.engine.sync_instruments("extra").await.unwrap(), 1);
    // Turning it on again changes nothing and builds nothing.
    f.engine.set_module_enabled("extra", true).await.unwrap();
    assert_eq!(f.world.built().len(), 3);
    let reopened = f.open();
    assert_eq!(states(&reopened).await[1], ("extra", true));
    f.store()
        .set_settings(&[("module.extra.consentRev", "0")], 1, false)
        .unwrap();
    reopened.sync_modules().await.unwrap();
    assert_eq!(states(&reopened).await[1], ("extra", false));
    assert!(
        reopened
            .gate()
            .check(&Url::parse("https://api.extra.test/").unwrap())
            .is_err()
    );
}

#[tokio::test]
async fn switches_in_a_row_leave_the_gate_and_the_file_agreeing() {
    let f = fixture().await;
    for round in 0..5 {
        let (a, b, c) = tokio::join!(
            f.engine.set_module_enabled("feed", false),
            f.engine.set_module_enabled("feed", true),
            f.engine.set_module_enabled("feed", round % 2 == 0),
        );
        for result in [a, b, c] {
            result.unwrap();
        }
        let on = f.states().await[0].1;
        assert_eq!(f.allowed("https://api.feed.test/x"), on, "round {round}");
        let stored = f
            .store()
            .settings()
            .unwrap()
            .into_iter()
            .find(|(k, _)| k == "module.feed.enabled")
            .map(|(_, v)| v);
        assert_eq!(stored.as_deref(), Some(if on { "true" } else { "false" }));
        assert_eq!(
            f.engine.sync_instruments("feed").await.is_ok(),
            on,
            "round {round}"
        );
    }
}

#[tokio::test]
async fn a_switch_made_by_another_process_is_followed() {
    let f = fixture().await;
    let other = f.open();
    other.sync_modules().await.unwrap();
    let mut events = other.module_events();

    f.engine.set_module_enabled("feed", false).await.unwrap();
    assert_eq!(states(&other).await[0], ("feed", true));
    other.sync_modules().await.unwrap();
    assert_eq!(states(&other).await[0], ("feed", false));
    assert_eq!(events.try_recv().unwrap(), ModulesChanged);
    assert!(
        other
            .gate()
            .check(&Url::parse("https://api.feed.test/").unwrap())
            .is_err()
    );
    assert!(matches!(
        other.sync_instruments("feed").await,
        Err(EngineError::ModuleOff { module: "feed" })
    ));
    // Nothing changed since: the next look tells nobody.
    other.sync_modules().await.unwrap();
    assert!(events.try_recv().is_err());

    // The loop the app runs sees a switch within its two seconds.
    let other = Arc::new(other);
    let service = Arc::clone(&other);
    tokio::spawn(async move { service.run_modules().await });
    f.engine.set_module_enabled("feed", true).await.unwrap();
    tokio::time::timeout(Duration::from_millis(2500), events.recv())
        .await
        .expect("the switch was not seen in time")
        .unwrap();
    assert_eq!(states(&other).await[0], ("feed", true));
}

#[tokio::test]
async fn an_engine_with_fixed_providers_has_no_modules() {
    let dir = tempfile::tempdir().unwrap();
    let world = Arc::new(World::default());
    let provider = Arc::new(FakeProvider {
        source: "feed",
        world: Arc::clone(&world),
    });
    let engine = Engine::open(dir.path(), None, vec![provider as Arc<dyn Provider>]).unwrap();
    assert_eq!(engine.modules().await.unwrap(), vec![]);
    assert_eq!(
        refused(engine.set_module_enabled("feed", false).await),
        "no module \"feed\""
    );
    engine.sync_modules().await.unwrap();
    assert_eq!(engine.sync_instruments("feed").await.unwrap(), 1);
    assert!(engine.gate().allowed().is_empty());
}
