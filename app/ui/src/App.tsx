import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { backend, firstUpdateCheckMs } from "./backend";
import type { ConnectionState, Instrument, InstrumentId, TimeframeCode } from "./backend/types";
import { withCandles } from "./chart/candleColors";
import { dark, light } from "./chart/theme";
import { ChartView, Loading } from "./components/ChartView";
import { DrawingToolbar } from "./components/DrawingToolbar";
import { IndicatorsDialog } from "./components/IndicatorsDialog";
import { Settings, type SettingsSection } from "./components/Settings";
import { chartTypeKey, copyImageKey, helpKey, settingsKey, volumeKey } from "./shortcuts";
import { markPointerFocus } from "./focus";
import { StatusBar } from "./components/StatusBar";
import { tfLabel } from "./components/TimeframePicker";
import { SymbolSearch, type SearchMode } from "./components/SymbolSearch";
import { IntervalInput } from "./components/IntervalInput";
import { typeKey } from "./chart/drawings/keys";
import { TopBar } from "./components/TopBar";
import { Watchlist } from "./components/Watchlist";
import { AlertsPanel, AlertToast } from "./components/AlertsPanel";
import { t, useLanguage } from "./i18n";
import { moduleTitle, sourceName } from "./labels";
import { alertStore } from "./state/alerts";
import { moduleStore } from "./state/modules";
import { playAlertSound } from "./sound";
import { settings } from "./state/appSettings";
import { useSetting } from "./state/settings";
import { parseLastInstrument } from "./settings";
import { drawingStore } from "./state/drawings";
import { indicatorStore } from "./state/indicators";
import { replayStore } from "./state/replay";
import { updateStore } from "./state/update";

type ThemeName = "dark" | "light";
/** Opened when the watchlist is empty at startup. */
const DEFAULT_SYMBOL = "BTCUSDT";

const sameId = (a: InstrumentId, b: InstrumentId) => a.source === b.source && a.symbol === b.symbol;

/** How long a status bar message stays. */
const NOTICE_MS = 2000;
/** How long the camera button shows its check. */
const COPIED_MS = 1500;

export function App() {
  const lang = useLanguage(); // re-render everything when the language changes
  const themeName = useSetting(settings, "appearance.theme");
  const candles = useSetting(settings, "appearance.candles");
  const [current, setCurrent] = useState<InstrumentId | null>(null);
  // The last chart opens again, unless the user turned that off.
  const [tf, setTf] = useState<TimeframeCode>(() => (settings.get("chart.restoreLast") ? settings.get("chart.lastTimeframe") : "1h"));
  const logScale = useSetting(settings, "chart.logScale");
  const chartType = useSetting(settings, "chart.type");
  const heikinNoticeSeen = useSetting(settings, "chart.heikinNoticeSeen");
  const volumeMode = useSetting(settings, "chart.volumeMode");
  const countdown = useSetting(settings, "chart.countdown");
  // Where the volume was last shown, for Alt+V to bring it back there (over the price after a start with it hidden).
  const shownVolume = useRef<"overlay" | "pane">(volumeMode === "pane" ? "pane" : "overlay");
  useEffect(() => {
    if (volumeMode !== "hidden") shownVolume.current = volumeMode;
  }, [volumeMode]);
  const snapshotMark = useSetting(settings, "chart.snapshotMark");
  const snapshotAlerts = useSetting(settings, "chart.snapshotAlerts");
  const legendPrices = useSetting(settings, "chart.legendPrices");
  const legendValues = useSetting(settings, "chart.legendIndicatorValues");
  const [connection, setConnection] = useState<ConnectionState>("connecting");
  // A message of the last action in the status bar, gone after two seconds.
  const [notice, setNotice] = useState<{ text: string; n: number } | null>(null);
  // What copies an image of the chart; the chart view sets it.
  const copyImageRef = useRef<(() => Promise<boolean>) | null>(null);
  const showNotice = useCallback((text: string) => setNotice((p) => ({ text, n: (p?.n ?? 0) + 1 })), []);
  // The camera button shows a check for a moment after a copy.
  const [copied, setCopied] = useState(0);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(0), COPIED_MS);
    return () => clearTimeout(timer);
  }, [copied]);
  // Copies an image of the chart; with no chart on screen says so.
  const copyImage = useCallback(() => {
    const copy = copyImageRef.current;
    if (!copy) return showNotice(t("snapshot.noChart"));
    void copy().then((ok) => ok && setCopied((n) => n + 1));
  }, [showNotice]);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(null), NOTICE_MS);
    return () => clearTimeout(timer);
  }, [notice]);
  const [watchlist, setWatchlistState] = useState<InstrumentId[]>([]);
  const [savedVersion, setSavedVersion] = useState(0);
  /** The open search dialog and what ↵ does in it; null when closed. */
  const [searchMode, setSearchMode] = useState<SearchMode | null>(null);
  // The letter typed at the chart that opened the search, and the digit that opened the timeframe window.
  const [searchText, setSearchText] = useState("");
  const [intervalText, setIntervalText] = useState<string | null>(null);
  const watchlistVisible = useSetting(settings, "layout.watchlistVisible");
  const logLineHint = useSetting(settings, "hints.logLine");
  /** Waiting for the instrument list to open the default pair (first run). */
  const [waitingDefault, setWaitingDefault] = useState(true);
  const [indicators] = useState(() => indicatorStore(backend));
  const [indicatorsOpen, setIndicatorsOpen] = useState(false);
  /** The open settings window's section; null when closed. */
  const [settingsSection, setSettingsSection] = useState<SettingsSection | null>(null);
  const [drawings] = useState(() => drawingStore(backend, settings));
  const [updates] = useState(() => updateStore(backend, settings));
  const [replay] = useState(() => replayStore(backend, settings));
  const [alerts] = useState(() => alertStore(backend, () => settings.get("alerts.sound") && playAlertSound(settings.get("alerts.volume") / 100)));
  useEffect(() => alerts.state.start(), [alerts]);
  const [modules] = useState(() => moduleStore(backend));
  useEffect(() => modules.state.start(), [modules]);
  // The sources of the modules that are off, as a stable key: their pairs show no live data.
  const offKey = useSyncExternalStore(modules.subscribe, () =>
    modules.state.list
      .filter((m) => !m.enabled)
      .flatMap((m) => m.sources)
      .join(","),
  );
  const offSources = useMemo(() => offKey.split(",").filter(Boolean), [offKey]);
  // The module to turn on when no module with pairs is on; null when one is.
  const idleModule = useSyncExternalStore(modules.subscribe, () => modules.state.idleModule()?.id ?? null);
  // OS notifications of fired alerts are written in Rust, in the UI's language.
  useEffect(() => {
    backend.setLanguage(lang).catch((e: unknown) => console.error("setting the language failed", e));
  }, [lang]);
  const replayPhase = useSyncExternalStore(replay.subscribe, () => replay.state.phase);
  // The replayed pair as a stable key: the watchlist hides its live quote until the backtest is over.
  const replayingKey = useSyncExternalStore(replay.subscribe, () => {
    const v = replay.state.phase === "on" && !replay.state.finished ? replay.state.view : null;
    return v ? JSON.stringify(v.instrument.id) : null;
  });
  const replaying = useMemo(() => (replayingKey ? (JSON.parse(replayingKey) as InstrumentId) : null), [replayingKey]);

  // The chart the user picked is the one to open on the next start; a replay or a watched agent
  // shows a chart of its own, which is not stored.
  useEffect(() => {
    if (!current || replayPhase !== "off") return;
    void settings.set("chart.lastInstrument", `${current.source}/${current.symbol}`);
    void settings.set("chart.lastTimeframe", tf);
  }, [current, tf, replayPhase]);

  // Follow events of a watched agent session go to the replay.
  useEffect(() => backend.onAgentSession((e) => replay.state.agentEvent(e)), [replay]);

  // An opened replay file shows its own instrument and timeframe.
  useEffect(() => {
    replay.state.onSwitch((id, at) => {
      setCurrent(id);
      setTf(at);
    });
    return () => replay.state.onSwitch(null);
  }, [replay]);

  // Update checks: the first one waits for the chart, then once a day, unless turned off. Timers
  // stop while the Mac sleeps, so a window shown again looks for a due check at once.
  useEffect(() => {
    const state = updates.state;
    state.start(firstUpdateCheckMs);
    const onVisible = () => {
      if (document.visibilityState === "visible") state.wake();
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      document.removeEventListener("visibilitychange", onVisible);
      state.stop();
    };
  }, [updates]);

  // Installed modules and the chart's instances; on a cold start the engine may answer late.
  useEffect(() => {
    // A failure stays in `loadError`: the dialog shows it and retries.
    indicators.state.load().catch((e: unknown) => console.error("loading the indicators failed", e));
  }, [indicators]);

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = themeName;
  }, [themeName]);

  // A button clicked with the mouse shows no focus ring; one reached with Tab does.
  useEffect(() => markPointerFocus(), []);

  const showWatchlist = (visible: boolean) => void settings.set("layout.watchlistVisible", visible);
  const changeTheme = (name: ThemeName) => void settings.set("appearance.theme", name);

  // Connection: the current state first, then every change.
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | null = null;
    void backend.getConnection().then((s) => alive && setConnection(s));
    void backend
      .onConnection((s) => alive && setConnection(s))
      .then((unlisten) => {
        if (alive) stop = unlisten;
        else unlisten();
      });
    return () => {
      alive = false;
      stop?.();
    };
  }, []);

  // Startup: the watchlist, and the last pair on the chart when it is still known, else the
  // watchlist's first pair. With an empty watchlist the default pair opens; on a first run the
  // instrument list is still empty, so the pick is retried when the background sync reports it is done.
  useEffect(() => {
    let alive = true;
    let stop: (() => void) | null = null;
    const pickDefault = async () => {
      const found =
        (await backend.searchInstruments(DEFAULT_SYMBOL)).find((i) => i.id.symbol === DEFAULT_SYMBOL) ??
        (await backend.searchInstruments("BTC-PERP")).find((i) => i.id.source === "lighter" && i.id.symbol === "BTC-PERP");
      if (!alive) return false;
      if (found) setCurrent((c) => c ?? found.id);
      return found !== undefined;
    };
    void (async () => {
      const ids = await backend.getWatchlist();
      if (!alive) return;
      setWatchlistState(ids);
      const last = settings.get("chart.restoreLast") ? parseLastInstrument(settings.get("chart.lastInstrument")) : null;
      // A failed lookup is an unknown pair: the watchlist's first opens instead.
      const known =
        last !== null &&
        (await backend.searchInstruments(last.symbol).then(
          (found) => found.some((i) => sameId(i.id, last)),
          (e: unknown) => {
            console.error("looking up the last pair failed", e);
            return false;
          },
        ));
      if (last && known) {
        if (alive) setCurrent((c) => c ?? last);
        return;
      }
      if (!alive) return;
      if (ids[0]) {
        setCurrent((c) => c ?? ids[0]!);
        return;
      }
      // Listen first, then look: a sync that ends in between is still seen.
      const unlisten = await backend.onInstrumentsSynced(() => {
        pickDefault()
          .then(() => alive && setWaitingDefault(false))
          .catch((e: unknown) => {
            console.error("loading the watchlist failed", e);
            if (alive) setWaitingDefault(false);
          });
      });
      if (!alive) return unlisten();
      stop = unlisten;
      // Nothing more to wait for once the list is synced, found or not.
      if ((await pickDefault()) || (await backend.instrumentsReady())) setWaitingDefault(false);
    })()
      .catch((e: unknown) => {
        console.error("loading the watchlist failed", e);
        if (alive) setWaitingDefault(false);
      });
    return () => {
      alive = false;
      stop?.();
    };
  }, []);

  const saveWatchlist = useCallback((ids: InstrumentId[]) => {
    setWatchlistState(ids);
    backend
      .setWatchlist(ids)
      .then(() => setSavedVersion((v) => v + 1))
      .catch((e: unknown) => console.error("saving the watchlist failed", e));
  }, []);

  const addToWatchlist = (i: Instrument) => {
    if (!watchlist.some((id) => sameId(id, i.id))) saveWatchlist([...watchlist, i.id]);
  };

  // ⌘, / Ctrl+, opens the settings; ? opens them on the keyboard shortcuts.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const section: SettingsSection | null = helpKey(e) ? "shortcuts" : settingsKey(e) ? "appearance" : null;
      if (!section) return;
      e.preventDefault();
      // An open window keeps its section on ⌘, and moves to the shortcuts on ?.
      setSettingsSection((open) => (open && section === "appearance" ? open : section));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const closeSettings = useCallback(() => setSettingsSection(null), []);

  // Alt+1..5 picks a chart type, Alt+V moves the volume on and Alt+C copies an image (by the physical key: on macOS Alt changes the typed character).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (copyImageKey(e)) {
        e.preventDefault();
        copyImage();
        return;
      }
      if (volumeKey(e)) {
        // Alt+V hides the volume, and shows it again where it was: over the price or in its pane.
        e.preventDefault();
        const now = settings.get("chart.volumeMode");
        void settings.set("chart.volumeMode", now === "hidden" ? shownVolume.current : "hidden");
        return;
      }
      const id = chartTypeKey(e);
      if (!id) return;
      e.preventDefault();
      void settings.set("chart.type", id);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // ⌘K / Ctrl+K opens the search from anywhere.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearchText("");
        setSearchMode("open");
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // A letter typed at the chart opens the search with it, a digit the timeframe window. Not while
  // a dialog or a menu is open (after a click WebKit leaves the focus on the body) or a replay start is picked.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!settings.get("chart.typeToSearch") || replay.state.phase === "picking") return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"]')) return;
      const k = typeKey(e);
      if (!k) return;
      e.preventDefault();
      if ("search" in k) {
        setSearchText(k.search);
        setSearchMode("open");
      } else setIntervalText(k.interval);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [settings, replay]);

  // Another pair ends the replay: with trades it waits for the replay bar's question first.
  const openPair = useCallback(
    (id: InstrumentId) => {
      if (current && sameId(current, id)) return;
      replay.state.requestSwitch(() => setCurrent(id));
    },
    [current, replay],
  );

  const theme = useMemo(() => withCandles(themeName === "dark" ? dark : light, candles), [themeName, candles]);
  useLayoutEffect(() => {
    const root = document.documentElement.style;
    root.setProperty("--rise", theme.rise);
    root.setProperty("--fall", theme.fall);
  }, [theme]);
  // Nothing is live for the open pair, or for any pair when none is open.
  const moduleOff = current ? offSources.includes(current.source) : idleModule !== null;
  return (
    <div className="app">
      <TopBar
        current={current}
        tf={tf}
        onTf={setTf}
        chartType={chartType}
        onChartType={(id) => void settings.set("chart.type", id)}
        logScale={logScale}
        onLogScale={(on) => void settings.set("chart.logScale", on)}
        connection={connection}
        moduleOff={moduleOff}
        theme={themeName}
        onTheme={changeTheme}
        onSettings={() => setSettingsSection("appearance")}
        onCopyImage={copyImage}
        copied={copied > 0}
        onSearch={() => setSearchMode("open")}
        onIndicators={() => setIndicatorsOpen(true)}
        replayPhase={replayPhase}
        onReplay={() => {
          const r = replay.state;
          if (r.phase === "off") r.pick();
          else void r.requestExit();
        }}
        watchlistHidden={!watchlistVisible}
        onShowWatchlist={() => showWatchlist(true)}
      />
      <div className="main">
        <DrawingToolbar store={drawings} />
        <div className="chart-col">
          {!current && idleModule && (
            <div className="loading" data-testid="start-module-off">
              <div className="title">{t("start.moduleOff", { name: moduleTitle(idleModule) })}</div>
              <div className="detail">{t("start.moduleOff.detail")}</div>
              <button type="button" className="text-button bordered" data-testid="start-module-off-settings" onClick={() => setSettingsSection("modules")}>
                {t("banner.openSettings")}
              </button>
            </div>
          )}
          {!current && !idleModule && waitingDefault && (
            <Loading symbol={DEFAULT_SYMBOL} tf={tfLabel(tf)} source={sourceName("binance")} />
          )}
          {current && (
            <ChartView
              backend={backend}
              id={current}
              tf={tf}
              theme={theme}
              priceMode={logScale ? "log" : "linear"}
              chartType={chartType}
              volumeMode={volumeMode}
              countdown={countdown}
              onVolumeMode={(mode) => void settings.set("chart.volumeMode", mode)}
              onLogScale={(on) => void settings.set("chart.logScale", on)}
              onChartSettings={() => setSettingsSection("chart")}
              snapshotMark={snapshotMark}
              snapshotAlerts={snapshotAlerts}
              legendPrices={legendPrices}
              legendValues={legendValues}
              onLegendPrices={(on) => void settings.set("chart.legendPrices", on)}
              onLegendValues={(on) => void settings.set("chart.legendIndicatorValues", on)}
              onNotice={showNotice}
              copyImageRef={copyImageRef}
              heikinNoticeSeen={heikinNoticeSeen}
              onHeikinNoticeSeen={() => void settings.set("chart.heikinNoticeSeen", true)}
              connection={connection}
              indicators={indicators}
              drawings={drawings}
              replay={replay}
              alerts={alerts}
              modules={modules}
              onModuleSettings={() => setSettingsSection("modules")}
              logLineHint={logLineHint}
              onLogLineHint={() => void settings.set("hints.logLine", false)}
            />
          )}
        </div>
        {watchlistVisible && (
          <div className="side">
            <Watchlist
              backend={backend}
              ids={watchlist}
              savedVersion={savedVersion}
              current={current}
              replaying={replaying}
              offSources={offSources}
              onOpen={openPair}
              onChange={saveWatchlist}
              onAdd={() => setSearchMode("add")}
              onHide={() => showWatchlist(false)}
            />
            <AlertsPanel store={alerts} drawings={drawings} replaying={replaying} offSources={offSources} onOpen={openPair} />
          </div>
        )}
        <AlertToast store={alerts} drawings={drawings} />
      </div>
      <StatusBar
        source={sourceName(current?.source ?? "binance")}
        connection={connection}
        moduleOff={moduleOff}
        notice={notice?.text ?? null}
        updates={updates}
      />
      {indicatorsOpen && (
        <IndicatorsDialog backend={backend} store={indicators} onClose={() => setIndicatorsOpen(false)} />
      )}
      {settingsSection && (
        <Settings
          section={settingsSection}
          onSection={setSettingsSection}
          onClose={closeSettings}
          drawings={drawings}
          replay={replay}
          updates={updates}
          modules={modules}
          backend={backend}
        />
      )}
      {searchMode && (
        <SymbolSearch
          backend={backend}
          mode={searchMode}
          offModule={idleModule}
          onModuleSettings={() => setSettingsSection("modules")}
          onOpen={(i) => openPair(i.id)}
          onAdd={addToWatchlist}
          onClose={() => setSearchMode(null)}
          initialQuery={searchText}
        />
      )}
      {intervalText !== null && <IntervalInput initial={intervalText} onPick={setTf} onClose={() => setIntervalText(null)} />}
    </div>
  );
}
