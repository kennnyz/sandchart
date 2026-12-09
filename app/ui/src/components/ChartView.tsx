import { Bell, BellOff, ChevronsDown, ChevronsUp, Copy, EyeOff, ImageDown, Lock, LockOpen, Settings, Settings2, Trash2 } from "lucide-react";
import { levelAt, watchOf } from "../alertLevel";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type MutableRefObject } from "react";
import type { Backend, ConnectionState, Drawing, InstrumentId, MarkNote, TimeframeCode } from "../backend/types";
import { Chart, type AlertMenuAt, type ChartMenuAt, type PriceMenuAt } from "../chart/chart";
import type { LineText, ReplayAction } from "../chart/replay";
import { formatCountdown, formatDate, formatPrice, formatUtcClock } from "../chart/format";
import { priceMenuEntries } from "../chart/plus";
import { HorizontalLevelIcon } from "../icons";
import type { PriceScaleMode } from "../chart/scale";
import type { ChartTheme } from "../chart/theme";
import { chartType as chartTypeDef, type ChartTypeId } from "../chart/types/registry";
import type { VolumeMode } from "../chart/volume";
import { t, useLanguage } from "../i18n";
import { clip, type MarksHover } from "../chart/marks";
import { agentStatusText, altShortcutLabel, bannerText, deleteKeyLabel, enterKeyLabel, moduleTitle, sourceName } from "../labels";
import { ChartSession, type SessionState } from "../state/chartSession";
import { alertKey } from "../chart/drawings/keys";
import type { DrawingPatch } from "../chart/drawings/state";
import type { AlertStore } from "../state/alerts";
import type { DrawingStore } from "../state/drawings";
import type { IndicatorStore } from "../state/indicators";
import type { ModuleStore } from "../state/modules";
import { MAX_REPLAY_FILE_MIB, type ReplayController, type ReplayStore, type ReplayView } from "../state/replay";
import { Banner } from "./Banner";
import { DrawingStyle, type LineAlert } from "./DrawingStyle";
import { IndicatorLegend, indicatorLine } from "./IndicatorLegend";
import { IndicatorSettings } from "./IndicatorSettings";
import { Legend, trimZeros } from "./Legend";
import { legendLines, type LegendLine } from "./legendLines";
import { now } from "../clock";
import { Menu, type MenuEntry, type MenuItem } from "./Menu";
import { NoteEditor } from "./NoteEditor";
import { ReplayBar } from "./ReplayBar";
import { fillTime, ReplayStats } from "./ReplayStats";
import { tfLabel } from "./TimeframePicker";
import { Confirm } from "./Confirm";

export interface ChartViewProps {
  backend: Backend;
  id: InstrumentId;
  tf: TimeframeCode;
  theme: ChartTheme;
  priceMode: PriceScaleMode;
  chartType: ChartTypeId;
  volumeMode: VolumeMode;
  /** The countdown to the candle's close is on in the settings. */
  countdown: boolean;
  onVolumeMode: (mode: VolumeMode) => void;
  onLogScale: (on: boolean) => void;
  /** Opens Settings at the chart's section. */
  onChartSettings: () => void;
  /** Image settings: the brand strip under the chart, and the alert levels on it. */
  snapshotMark: boolean;
  snapshotAlerts: boolean;
  /** The legend shows the candle's prices and the indicators' values; the chart image follows. */
  legendPrices: boolean;
  legendValues: boolean;
  onLegendPrices: (on: boolean) => void;
  onLegendValues: (on: boolean) => void;
  /** Shows a short message in the status bar. */
  onNotice: (text: string) => void;
  /** Set to what copies an image of the chart, for the camera button and Alt+C. */
  copyImageRef: MutableRefObject<(() => Promise<boolean>) | null>;
  /** The Heikin Ashi notice was dismissed once; `onHeikinNoticeSeen` dismisses it. */
  heikinNoticeSeen: boolean;
  onHeikinNoticeSeen: () => void;
  connection: ConnectionState;
  indicators: IndicatorStore;
  drawings: DrawingStore;
  replay: ReplayStore;
  alerts: AlertStore;
  modules: ModuleStore;
  /** Opens the settings on the modules. */
  onModuleSettings: () => void;
  /** The hint on a linear sloped line on the log scale is still to be shown, and its answer. */
  logLineHint: boolean;
  onLogLineHint: () => void;
}

const NO_VALUES = new Map<string, Map<string, number>>();
/** Height of the notice line under the legend (CSS px, as `.chart-notice` lays it out). */
const NOTICE_HEIGHT = 30;

/** A menu of the chart itself: the "+" at the crosshair price, or a right click on an alert level; `n` counts the openings. */
type ChartMenu = ({ kind: "price" } & PriceMenuAt) | ({ kind: "alert" } & AlertMenuAt) | ({ kind: "chart" } & ChartMenuAt);

const VOLUME_MODES: readonly VolumeMode[] = ["overlay", "pane", "hidden"];

/** The menu's test id and accessible name for each kind of chart menu. */
function menuName(m: ChartMenu): { testId: string; label: string } {
  if (m.kind === "alert") return { testId: "alert-menu", label: t("alertMenu.label") };
  if (m.kind === "price") return { testId: "price-menu", label: t("priceMenu.label") };
  return m.area === "axis" ? { testId: "axis-menu", label: t("chartMenu.axisLabel") } : { testId: "chart-menu", label: t("chartMenu.label") };
}

/** Five small bars, one lit, and what is being loaded (Design Reference, States). */
export function Loading({ symbol, tf, source }: { symbol: string; tf: string; source: string }) {
  return (
    <div className="loading" data-testid="loading">
      <div className="bars">
        {[10, 16, 22, 14, 18].map((h, i) => (
          <span key={i} className={i === 2 ? "on" : undefined} style={{ height: h }} />
        ))}
      </div>
      <div className="title">{t("loading.title", { symbol, tf })}</div>
      <div className="detail">{t("loading.detail", { source })}</div>
    </div>
  );
}

/** The legend box the marks keep out of is rounded up to this many CSS px. */
const AVOID_STEP = 40;
/** A note in the marker tooltip is cut after this many characters. */
const TOOLTIP_NOTE_CHARS = 600;
/** The marks tip: its gap to the point, its largest share of the chart's height, and the room of its parts. */
const TIP_GAP = 12;
const TIP_MAX_SHARE = 0.6;
const TIP_PAD = 14;
const TIP_ROW_GAP = 6;
const TIP_MORE_H = 22;
/** The tip's largest width (its CSS max-width, borders included). */
const TIP_W = 360;

/**
 * The newest note at or before the shown cut, under the chart: up to three lines, then "…"; the
 * whole text in its tooltip. Its height changes only when its line count does.
 */
function NoteLine({ note }: { note: MarkNote }) {
  return (
    <div className="replay-note" data-testid="replay-note" data-time={note.time} title={note.text}>
      <div className="replay-note-clamp">
        <span className="replay-note-time mono">{fillTime(note.time)}</span>
        <span className="replay-note-sep"> · </span>
        <span className="replay-note-text" dir="auto">
          {note.text}
        </span>
      </div>
    </div>
  );
}

/** Where the marks tip goes: below the point, or above it when it would cross the plot's bottom; never off the top. */
export function tipTop(y: number, tipH: number, hostH: number): number {
  const below = y + TIP_GAP;
  if (below + tipH <= hostH - 4) return below;
  return Math.max(4, y - TIP_GAP - tipH);
}

/**
 * How many of the notes (heights in px, oldest first) fit in `maxH` with room left for a "… N more"
 * line; at least one, which the tooltip's max-height and fade clip when it alone is too tall.
 */
export function notesThatFit(heights: readonly number[], maxH: number, moreH: number): number {
  let used = 0;
  for (let i = 0; i < heights.length; i++) {
    const rest = i + 1 < heights.length ? moreH : 0;
    if (used + heights[i]! + rest > maxH) return Math.max(1, i);
    used += heights[i]!;
  }
  return heights.length;
}

/** The marks tip's left edge: right of its point, kept inside the chart (it is at most TIP_W wide). */
export function tipLeft(x: number, width: number): number {
  return Math.max(4, Math.min(x + 12, width - TIP_W - 8));
}

/**
 * What of the agent's marks is under the pointer: every note of that bar (oldest first), or a
 * drawing's read-only hint. At most TIP_MAX_SHARE of the plot high: notes that do not fit end in
 * "… N more in Notes" over a fade; above the point when it would cross the plot's bottom.
 */
function MarksTip({ hover, width, height }: { hover: MarksHover; width: number; height: number }) {
  const ref = useRef<HTMLDivElement>(null);
  // Two passes: with every note to see which fit, then with those to place it by its real height.
  const [fit, setFit] = useState<{ key: MarksHover; shown: number; top: number | null } | null>(null);
  const maxH = Math.floor(height * TIP_MAX_SHARE);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (fit?.key !== hover) {
      const rows = [...el.querySelectorAll<HTMLElement>('[data-testid="marks-tip-note"]')].map((r) => r.offsetHeight + TIP_ROW_GAP);
      const shown = hover.kind === "notes" ? notesThatFit(rows, maxH - TIP_PAD, TIP_MORE_H) : 0;
      setFit({ key: hover, shown, top: null });
      return;
    }
    if (fit.top === null) setFit({ ...fit, top: tipTop(hover.y, Math.min(el.offsetHeight, maxH), height) });
  }, [hover, maxH, height, fit]);
  const left = tipLeft(hover.x, width);
  const measured = fit?.key === hover ? fit : null;
  const notes = hover.kind === "notes" ? (measured ? hover.notes.slice(0, measured.shown) : hover.notes) : [];
  const more = hover.kind === "notes" && measured ? hover.notes.length - measured.shown : 0;
  return (
    <div
      ref={ref}
      className={more > 0 ? "marks-tip cut" : "marks-tip"}
      data-testid="marks-tip"
      data-kind={hover.kind}
      style={{ left, top: measured?.top ?? hover.y + TIP_GAP, maxHeight: maxH, visibility: measured?.top != null ? "visible" : "hidden" }}
      role="tooltip"
    >
      {hover.kind === "notes" ? (
        <>
          {notes.map((n, i) => (
            <div key={i} className="marks-tip-note" data-testid="marks-tip-note">
              <span className="mono marks-tip-time">{fillTime(n.time)}</span>
              <span dir="auto">{clip(n.text, TOOLTIP_NOTE_CHARS)}</span>
            </div>
          ))}
          {more > 0 && (
            <div className="marks-tip-more" data-testid="marks-tip-more">
              {t("agent.notes.more", { n: more })}
            </div>
          )}
        </>
      ) : (
        <div data-testid="marks-tip-drawing">
          {t("agent.drawing")}
          {hover.label ? <span className="marks-tip-label"> · {hover.label}</span> : null}
        </div>
      )}
    </div>
  );
}

/** The words and number formats of the replay's lines, in the pair's scales. */
function lineText(v: ReplayView): LineText {
  const { priceScale, qtyScale, quote } = v.instrument;
  return {
    qty: (q) => formatPrice(q, qtyScale),
    money: (m) => `${m > 0 ? "+" : m < 0 ? "−" : ""}${formatPrice(Math.abs(m), priceScale)} ${quote}`,
    order: (side) => `${t(`ticket.order.${side}`)} ${t("ticket.order.limit")}`,
    stop: t("ticket.stop"),
    take: t("ticket.take"),
  };
}

/** A replay line's × or drag, sent as the session's command; true when the session took it. */
async function replayAction(r: ReplayController, a: ReplayAction): Promise<boolean> {
  switch (a.kind) {
    case "close":
      await r.closeTrade();
      break;
    case "cancel":
      await r.cancelOrder(a.id);
      break;
    case "modify":
      await r.modifyOrder(a.id, { price: a.price });
      break;
    case "protect":
      await r.protect(a);
      break;
  }
  return r.error === null;
}

/** «Buy limit #3 cancelled: below the stop». */
function cancelNoticeText(n: NonNullable<ReplayController["cancelNotice"]>): string {
  const orders = n.orders
    .map((o) => (o.side ? `${t(`ticket.order.${o.side}`)} ${t("ticket.order.limit")} #${o.id}` : `${t("replay.cancelled.order")} #${o.id}`))
    .join(", ");
  const side = n.orders.at(-1)?.side === "sell" ? "sell" : "buy";
  return t(n.reason === "below_stop" ? `replay.cancelled.below_stop.${side}` : "replay.cancelled.position_closed", { orders });
}

/**
 * Where the shown bar is while watching or reviewing, and how far the newest is, with the way
 * there. It stays while watching (only its words change), so nothing moves as bars come.
 */
function PastStrip({ replay: r }: { replay: ReplayController }) {
  const p = r.pastStrip;
  if (!p) return null;
  const kind = p.review ? "end" : "agent";
  const key = p.behind === 0 ? `review.strip.newest.${kind}` : p.behind === 1 ? `review.strip.${kind}.one` : `review.strip.${kind}`;
  return (
    <div className="replay-past" data-testid="replay-past" data-behind={p.behind}>
      <span className="replay-past-text">{t(key, { time: fillTime(p.time), n: p.behind })}</span>
      <button
        className="text-button"
        data-testid="replay-past-newest"
        style={{ visibility: p.behind > 0 ? "visible" : "hidden" }}
        onClick={() => void r.watchToNewest()}
      >
        {r.newestIsLive ? t("agent.goLive") : t("review.toEnd")}
      </button>
    </div>
  );
}

/** The chart column: banner, canvas with legend and states; a `ChartSession` feeds it. */
export function ChartView({
  backend,
  id,
  tf,
  theme,
  priceMode,
  chartType,
  volumeMode,
  countdown,
  onVolumeMode,
  onLogScale,
  onChartSettings,
  snapshotMark,
  snapshotAlerts,
  legendPrices,
  legendValues,
  onLegendPrices,
  onLegendValues,
  onNotice,
  copyImageRef,
  heikinNoticeSeen,
  onHeikinNoticeSeen,
  connection,
  indicators,
  drawings,
  replay,
  alerts,
  modules,
  onModuleSettings,
  logLineHint,
  onLogLineHint,
}: ChartViewProps) {
  const lang = useLanguage();
  const hostRef = useRef<HTMLDivElement>(null);
  const [parts, setParts] = useState<{ chart: Chart; session: ChartSession } | null>(null);
  const [state, setState] = useState<SessionState | null>(null);
  const [hover, setHover] = useState<number | null>(null);
  const [hostHeight, setHostHeight] = useState(0);
  const [hostWidth, setHostWidth] = useState(0);
  const [chartMenu, setChartMenu] = useState<(ChartMenu & { n: number }) | null>(null);
  const [settings, setSettings] = useState<{ instance: string; top: number; bottom: number; left: number } | null>(
    null,
  );
  useSyncExternalStore(indicators.subscribe, indicators.version);
  useSyncExternalStore(drawings.subscribe, drawings.version);
  useSyncExternalStore(replay.subscribe, replay.version);
  useSyncExternalStore(alerts.subscribe, alerts.version);
  useSyncExternalStore(modules.subscribe, modules.version);
  const rp = replay.state;
  /** The chart the props ask for, read when a replay ends. */
  const wanted = useRef({ id, tf });
  wanted.current = { id, tf };
  const ind = indicators.state;
  const textEdit = drawings.state.textEdit;
  const styleEdit = drawings.state.styleEdit;
  const menuEdit = drawings.state.menu;
  const drawingError = drawings.state.error;
  /** Chart and first bar time of the last recompute; a change of either recomputes at once. */
  const computedFor = useRef<{ key: string; first: number } | null>(null);

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    const chart = new Chart(host, theme);
    const session = new ChartSession(backend, chart, setState);
    chart.onCrosshair(setHover);
    chart.onNeedOlder(() => void session.loadOlder());
    setParts({ chart, session });
    const resize = new ResizeObserver(() => {
      setHostHeight(host.clientHeight);
      setHostWidth(host.clientWidth);
    });
    resize.observe(host);
    return () => {
      resize.disconnect();
      session.close();
      ind.clear();
      chart.destroy();
      setParts(null);
    };
    // Created once per backend; theme and mode are applied by their own effects.
  }, [backend]);

  const chart = parts?.chart ?? null;
  useEffect(() => chart?.setTheme(theme), [chart, theme]);
  useEffect(() => chart?.setPriceMode(priceMode), [chart, priceMode]);
  useEffect(() => chart?.setChartType(chartType), [chart, chartType]);
  useEffect(() => chart?.setVolume(volumeMode), [chart, volumeMode]);
  useEffect(() => {
    chart?.setHistoryLabel((first) => [t("history.start"), t("history.first", { date: formatDate(first) })]);
  }, [chart, lang]);

  // The chart reports drawing changes to the controller, which stores them; attached before the first load.
  useEffect(() => (chart ? drawings.state.attach(chart) : undefined), [chart, drawings]);

  const { source, symbol } = id;
  useEffect(() => {
    if (chart) void drawings.state.open({ source, symbol });
  }, [chart, drawings, source, symbol]);

  useEffect(() => {
    if (!parts) return;
    // Another timeframe of the replayed pair: the replay shows it (re-basing to a lower one)
    // and keeps its trades; its bars come through the feed, which drops the old results.
    if (rp.replays({ source, symbol })) {
      void rp.setTimeframe(tf);
      return;
    }
    // Results of the old chart would align by time on the new one: drop them first.
    ind.clear();
    computedFor.current = null;
    parts.chart.setIndicators(ind.layers(), 0);
    // Another pair was picked: the replay ends, and this chart loads live.
    if (rp.phase !== "off") void rp.exit(false);
    void parts.session.open({ source, symbol }, tf);
  }, [parts, source, symbol, tf, ind, rp]);

  // The pair's module was turned on or off, or its cache was cleared: the chart loads again,
  // from the provider or from what the cache still has.
  const offModule = modules.state.offModule(source);
  const moduleKey = offModule ? `${offModule.id}:${offModule.candles === 0 ? "empty" : "cached"}` : "";
  // No countdown without a "now": in a replay or while watching an agent, or with no live data (the module is off).
  const counting = countdown && rp.phase === "off" && !offModule;
  useEffect(() => {
    chart?.setCountdown(counting ? (ms) => formatCountdown(ms, (d, h) => t("countdown.days", { d, h })) : null);
  }, [chart, counting, lang]);
  const loadedModuleKey = useRef(moduleKey);
  useEffect(() => {
    if (!parts || loadedModuleKey.current === moduleKey) return;
    loadedModuleKey.current = moduleKey;
    // A replay shows its own bars; the live chart loads when it ends.
    if (rp.phase !== "off") return;
    ind.clear();
    computedFor.current = null;
    parts.chart.setIndicators(ind.layers(), 0);
    void parts.session.open(wanted.current.id, wanted.current.tf);
  }, [parts, moduleKey, ind, rp]);

  // The replay puts its revealed bars on the chart, and the live chart back when it ends.
  useEffect(() => {
    if (!parts) return;
    // The bars are swapped: indicator results and position outcomes of the old ones must go.
    const swapped = () => {
      ind.clear();
      computedFor.current = null;
      drawings.state.resetOutcomes();
    };
    return rp.attach({
      show(st) {
        swapped();
        parts.session.showReplay(st);
        if (st.caughtUp) void parts.session.followReplay();
      },
      append(bars) {
        parts.session.appendReplay(bars);
      },
      follow() {
        void parts.session.followReplay();
      },
      reload() {
        swapped();
        const { id: to, tf: at } = wanted.current;
        void parts.session.open(to, at);
      },
    });
  }, [parts, rp, ind, drawings]);

  // Picking a start: a click on a bar of this chart starts the replay there.
  const picking = rp.phase === "picking";
  useEffect(() => {
    if (!chart || !picking) return;
    chart.setPick((time) => void rp.start({ source, symbol }, tf, time));
    return () => chart.setPick(null);
  }, [chart, picking, rp, source, symbol, tf]);

  const replayView = rp.phase === "on" ? rp.view : null;
  // The replay's marks: the agent's drawings and notes on the chart, its indicators next to the user's.
  const marks = rp.phase === "on" ? rp.marks : null;
  useEffect(() => {
    chart?.setMarks(marks ? { drawings: marks.drawings, notes: marks.notes, focus: rp.focusedNote } : null);
  }, [chart, marks, rp.focusedNote]);
  useEffect(() => {
    ind.setAgent(marks?.indicators ?? []);
  }, [ind, marks]);
  const legendKey = useRef("");
  // The marks keep out of the legend's box (lines are not drawn in it, labels move below it): measured
  // after every render while there are agent drawings. Only the price plot's legend counts; an
  // indicator in its own pane has its legend there.
  useLayoutEffect(() => {
    const host = hostRef.current;
    if (!chart || !host) return;
    // Only labels need it (the agent's drawings, the replay's lines); and with none, no layout
    // read on every render (a crosshair move).
    if (!marks?.drawings.length && !replayView?.position && !replayView?.orders.length) {
      legendKey.current = "";
      chart.setMarksLegend(null);
      return;
    }
    const base = host.getBoundingClientRect();
    let box: { left: number; top: number; right: number; bottom: number } | null = null;
    for (const el of host.querySelectorAll<HTMLElement>('[data-testid="legend"], .ind-legend[data-pane="price"]')) {
      const r = el.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) continue;
      const b = { left: r.left - base.left, top: r.top - base.top, right: r.right - base.left, bottom: r.bottom - base.top };
      box = box
        ? { left: Math.min(box.left, b.left), top: Math.min(box.top, b.top), right: Math.max(box.right, b.right), bottom: Math.max(box.bottom, b.bottom) }
        : b;
    }
    // The box itself is sent, but only when it moved by a coarse step: the legend's width moves with
    // the values under the crosshair, and a new box repaints the base layer.
    const up = (v: number) => Math.ceil(v / AVOID_STEP) * AVOID_STEP;
    const key = box ? `${up(box.right)},${up(box.bottom)}` : "";
    if (key === legendKey.current) return;
    legendKey.current = key;
    chart.setMarksLegend(box && { left: Math.floor(box.left), top: Math.floor(box.top), right: Math.ceil(box.right), bottom: Math.ceil(box.bottom) });
  });
  useEffect(() => {
    chart?.setReplay(
      replayView
        ? {
            // Closed trades can be hidden; the open (or unfinished) one is always drawn.
            trades: rp.closedTradesShown ? replayView.trades : replayView.trades.filter((tr) => tr.reason === "open" || tr.reason === "unfinished"),
            time: replayView.time,
            close: replayView.close,
            cut: replayView.cut,
            label: t("replay.marker"),
            caughtUp: replayView.caughtUp,
            // Watching an agent, or a backtest that ended at real time: lines without a × or a drag.
            readOnly: rp.readOnly || rp.finished,
            position: replayView.position,
            orders: replayView.orders,
            text: lineText(replayView),
          }
        : null,
    );
  }, [chart, replayView, rp.readOnly, rp.finished, rp.closedTradesShown, lang]);
  useEffect(() => {
    if (!chart) return;
    chart.onReplayAction((a) => replayAction(rp, a));
    return () => chart.onReplayAction(null);
  }, [chart, rp]);
  // Stable, so the notes list's rows do not render again with every change of the replay.
  // A note picked in the list or on the chart: while watching or reviewing, the session is shown at
  // its moment (a seek), and its bar is brought into view.
  const showNote = useCallback(
    (time: number) => {
      void rp.seekToNote(time).then(() => chart?.showTime(time - 1));
    },
    [chart, rp],
  );
  useEffect(() => {
    if (!chart) return;
    chart.onNoteClick(showNote);
    return () => chart.onNoteClick(null);
  }, [chart, showNote]);
  // What of the agent's marks is under the pointer, for a tooltip (display only: nothing selects).
  const [marksHover, setMarksHover] = useState<MarksHover | null>(null);
  useEffect(() => {
    if (!chart) return;
    chart.onMarksHover(setMarksHover);
    return () => chart.onMarksHover(null);
  }, [chart]);
  const answerStopWatching = useCallback((yes: boolean) => (yes ? void rp.confirm() : rp.cancelConfirm()), [rp]);
  const pickByDate = useCallback(
    (time: number) => {
      const bar = chart?.barAtOrAfter(time);
      if (bar != null) void rp.start({ source, symbol }, tf, bar);
    },
    [chart, rp, source, symbol, tf],
  );

  const priceScale = state?.instrument?.priceScale ?? 0;
  const layers = ind.layers();
  // The legend reads values back from the chart, so it renders again once the chart has the layers.
  const [, setDrawn] = useState<unknown>(null);
  useLayoutEffect(() => {
    if (!chart) return;
    chart.setIndicators(layers, priceScale);
    setDrawn(layers);
  }, [chart, layers, priceScale]);

  // Recompute on every change of the candles: at once when the chart or its first bar
  // changed (loaded, older page, reset), debounced for live candles.
  const version = state?.version;
  useEffect(() => {
    if (!chart || !state?.id || !state.instrument || state.status !== "ready") return;
    const first = chart.candle(0);
    if (!first) return;
    const key = `${state.id.source}/${state.id.symbol}/${state.tf}`;
    const prev = computedFor.current;
    computedFor.current = { key, first: first.time };
    ind.recompute({ id: state.id, tf: state.tf, fromTime: first.time }, prev?.key !== key || prev.first !== first.time);
    // `state` is read for its id and tf, which change only together with `version`.
  }, [chart, ind, version, state?.status, state?.instrument]);

  // Position outcomes follow the candles: another timeframe, an older page, a new bar.
  useEffect(() => {
    if (!chart || !state?.id || state.status !== "ready" || chart.count === 0) return;
    const first = chart.candle(0)!;
    const last = chart.candle(chart.count - 1)!;
    drawings.state.candles(state.id, state.tf, first.time, last.time);
    // `state` is read for its id and tf, which change only together with `version`.
  }, [chart, drawings, version, state?.status]);

  // Active price alerts as levels on the chart, not over a replay's past bars; a press on
  // one picks it in the panel.
  const alertList = alerts.state.list;
  const replaying = rp.phase !== "off";
  useEffect(() => {
    if (!chart) return;
    chart.setAlerts(replaying ? [] : alertList);
    chart.onAlertClick((alertId) => alerts.state.select(alertId));
    return () => chart.onAlertClick(null);
  }, [chart, alerts, alertList, replaying]);
  // Lines with an active alert carry a bell tag.
  useEffect(() => {
    chart?.setDrawingAlerts(new Set(alertList.flatMap((a) => (a.active && a.kind.kind === "drawing" ? [a.kind.drawingId] : []))));
  }, [chart, alertList]);
  // A dragged level re-sets its alert at the new price, at the scale the chart shows it in.
  const scaleNow = state?.instrument?.priceScale ?? null;
  useEffect(() => {
    if (!chart || scaleNow === null) return;
    chart.onAlertMove((alertId, price) => alerts.state.movePrice(alertId, scaleNow, price));
    return () => chart.onAlertMove(null);
  }, [chart, alerts, scaleNow]);

  // The "+" at the crosshair price and a right click on an alert level open a menu of the chart.
  useEffect(() => {
    if (!chart) return;
    let n = 0;
    chart.onPriceMenu((at) => setChartMenu({ kind: "price", ...at, n: ++n }));
    chart.onAlertMenu((at) => setChartMenu({ kind: "alert", ...at, n: ++n }));
    chart.onChartMenu((at) => setChartMenu({ kind: "chart", ...at, n: ++n }));
    return () => {
      chart.onPriceMenu(null);
      chart.onAlertMenu(null);
      chart.onChartMenu(null);
    };
  }, [chart]);
  // Another pair: its menu would act on the old one.
  useEffect(() => setChartMenu(null), [source, symbol]);
  const closeChartMenu = useCallback(() => setChartMenu(null), []);

  // Alt+A: a price alert at the crosshair price, on the pair the chart shows.
  useEffect(() => {
    if (!chart) return;
    const onKey = (e: KeyboardEvent) => {
      // A replay shows past bars: the crosshair price is no price to watch now.
      if (!alertKey(e) || replay.state.phase !== "off") return;
      const at = chart.crosshairPrice();
      if (!at) return;
      e.preventDefault();
      void alerts.state.createPrice(at.instrument.id, at.instrument.priceScale, at.price);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [chart, alerts, replay]);

  // Deleting a line with an alert asks first: the engine deletes the alert with it, and undo cannot bring it back.
  useEffect(() => drawings.state.setAlertCheck((id) => alerts.state.forDrawing(id) !== undefined), [drawings, alerts]);
  const deleteQuestion = drawings.state.deleteQuestion;
  const answerDelete = useCallback((yes: boolean) => drawings.state.answerDelete(yes), [drawings]);

  const styled = styleEdit?.drawing;
  const lineAlert: LineAlert | undefined =
    styled && watchOf(styled.body) !== null
      ? {
          current: alerts.state.forDrawing(styled.id),
          edges: styled.body.kind === "channel",
          // Only a level the alert has now: none off the line, none for either edge of a channel.
          levelNow: (() => {
            const a = alerts.state.forDrawing(styled.id);
            const w = watchOf(styled.body);
            if (!a || !w || ("edges" in w && a.direction === "cross")) return null;
            const p = levelAt("one" in w ? w.one : a.direction === "above" ? w.edges.upper : w.edges.lower, Date.now());
            return p === null ? null : formatPrice(p, styled.priceScale);
          })(),
          // The drawing may still be on its way to the engine; the alert waits for it.
          onSet: (direction) => void alerts.state.setForDrawing(styled, direction, drawings.state.settled()),
          onRemove: () => {
            const a = alerts.state.forDrawing(styled.id);
            if (a) void alerts.state.remove(a.id);
          },
        }
      : undefined;

  const saveText = useCallback((text: string) => drawings.state.saveText(text), [drawings]);
  const cancelText = useCallback(() => drawings.state.cancelText(), [drawings]);
  const deleteText = useCallback(() => drawings.state.deleteText(), [drawings]);
  const restyle = useCallback((patch: DrawingPatch) => drawings.state.restyle(patch), [drawings]);
  const closeStyle = useCallback(() => drawings.state.closeStyle(), [drawings]);
  const deleteStyled = useCallback(() => drawings.state.deleteStyled(), [drawings]);
  const editStyledText = useCallback(() => {
    drawings.state.closeStyle();
    drawings.state.command("edit");
  }, [drawings]);
  const closeMenu = useCallback(() => drawings.state.menuAction(null), [drawings]);
  /** A line's alert from its menu: a crossing alert at once (the popover changes the direction), or its removal. */
  const lineAlertItems = (line: Drawing | null): MenuItem[] => {
    if (!line) return [];
    const current = alerts.state.forDrawing(line.id);
    const run = (fn: () => void) => () => {
      drawings.state.menuAction(null);
      fn();
    };
    return current
      ? [{ id: "remove-alert", label: t("drawingMenu.removeAlert"), icon: BellOff, onSelect: run(() => void alerts.state.remove(current.id)) }]
      : [
          {
            id: "add-alert",
            label: t("drawingMenu.addAlert"),
            title: t("drawingMenu.addAlert.title"),
            icon: Bell,
            onSelect: run(() => void alerts.state.setForDrawing(line, "cross", drawings.state.settled())),
          },
        ];
  };
  // Over several drawings the menu says how many it acts on.
  const label = (action: "lock" | "unlock" | "hide" | "remove") =>
    menuEdit && !menuEdit.single ? t(`drawingMenu.${action}N`, { n: menuEdit.ids.length }) : t(`drawingMenu.${action}`);
  const menuItems: MenuItem[] = menuEdit
    ? [
        menuEdit.locked
          ? { id: "unlock", label: label("unlock"), icon: LockOpen, onSelect: () => drawings.state.menuAction("unlock") }
          : { id: "lock", label: label("lock"), icon: Lock, onSelect: () => drawings.state.menuAction("lock") },
        { id: "hide", label: label("hide"), icon: EyeOff, onSelect: () => drawings.state.menuAction("hide") },
        ...lineAlertItems(menuEdit.line),
        {
          id: "remove",
          label: label("remove"),
          icon: Trash2,
          shortcut: deleteKeyLabel(),
          keys: ["Delete", "Backspace"],
          onSelect: () => drawings.state.menuAction("remove"),
        },
        ...(menuEdit.single
          ? [
              {
                id: "settings",
                label: t("drawingMenu.settings"),
                icon: Settings2,
                shortcut: enterKeyLabel(),
                onSelect: () => drawings.state.menuAction("settings"),
              },
            ]
          : []),
      ]
    : [];

  const pick = (run: () => void) => () => {
    setChartMenu(null);
    run();
  };
  // What the "+" offers at a price; the chart's menu starts with the same items.
  const priceItems = (instrument: NonNullable<ChartMenuAt["instrument"]>, at: number): MenuItem[] => {
    const price = formatPrice(at, instrument.priceScale);
    // A replay's prices are from the past: no alert there, a buy or sell limit at the price instead.
    const entries = priceMenuEntries(rp.phase !== "off" ? { finished: rp.finished, readOnly: rp.readOnly } : null);
    return entries.map((e): MenuItem => {
      const off = { disabled: e.disabled, title: e.realTime ? t("replay.realTime.title") : undefined };
      switch (e.id) {
        case "alert":
          return {
            id: "alert",
            label: t("priceMenu.alert", { symbol: instrument.id.symbol, price }),
            icon: Bell,
            shortcut: altShortcutLabel("A"),
            onSelect: pick(() => void alerts.state.createPrice(instrument.id, instrument.priceScale, at)),
          };
        case "hline":
          return {
            id: "hline",
            label: t("priceMenu.hline", { price }),
            icon: HorizontalLevelIcon,
            shortcut: altShortcutLabel("H"),
            onSelect: pick(() => drawings.state.addLevel(at)),
          };
        case "buy":
          return { id: "buy", label: t("priceMenu.buyLimit", { price }), icon: ChevronsUp, ...off, onSelect: pick(() => rp.openTicket("buy", at)) };
        case "sell":
          return { id: "sell", label: t("priceMenu.sellLimit", { price }), icon: ChevronsDown, ...off, onSelect: pick(() => rp.openTicket("sell", at)) };
      }
    });
  };
  // The chart as a PNG: the base layer at the last bar with the legend and the brand strip.
  const chartImage = async (): Promise<{ png: Uint8Array; name: string } | null> => {
    const inst = state?.instrument;
    if (!chart || !inst || chart.count === 0) return null;
    const last = chart.count - 1;
    const candle = chart.candle(last);
    const subtitle = `${tfLabel(tf)} · ${sourceName(source)}${chartTypeDef(chartType).synthetic ? ` · ${t(chartTypeDef(chartType).labelKey)}` : ""}`;
    const values = chart.indicatorValues(last);
    const rows = ind
      .allInstances()
      .filter((i) => !i.hidden)
      .map((i) => [i.instance, indicatorLine(ind, i, values.get(i.instance), theme, inst.priceScale, legendValues)] as const);
    const volume: LegendLine | null =
      volumeMode === "pane" && candle
        ? [
            { text: `${t("volume.legend")} `, color: theme.muted },
            { text: trimZeros(formatPrice(candle.volume, inst.qtyScale)), color: theme.fg },
          ]
        : null;
    const stamp = new Date(now()).toISOString();
    const name = `${symbol}-${tfLabel(tf)}-${stamp.slice(0, 10)}-${stamp.slice(11, 13)}${stamp.slice(14, 16)}.png`;
    const blob = await chart.snapshot({
      legend: legendLines({
        symbol,
        subtitle,
        candle,
        prevClose: chart.candle(last - 1)?.close ?? null,
        priceScale: inst.priceScale,
        qtyScale: inst.qtyScale,
        theme,
        prices: legendPrices,
      }),
      indicators: new Map(rows),
      volume,
      brand: snapshotMark
        ? { right: `${symbol} · ${tfLabel(tf)} · ${sourceName(source)} · ${stamp.slice(0, 10)} ${stamp.slice(11, 16)} UTC` }
        : null,
      alerts: snapshotAlerts,
    });
    return { png: new Uint8Array(await blob.arrayBuffer()), name };
  };
  // Saved where the user picks.
  const saveImage = async () => {
    try {
      const image = await chartImage();
      if (!image) return onNotice(t("snapshot.noChart"));
      const where = await backend.snapshotSave(image.png, image.name);
      if (where === null) return;
      const parts = where.split(/[\\/]/);
      const name = parts.pop() ?? where;
      const folder = parts.pop();
      onNotice(folder ? t("snapshot.savedIn", { name, folder }) : t("snapshot.saved", { name }));
    } catch (e) {
      console.error("snapshot save failed", e);
      onNotice(t("snapshot.failed"));
    }
  };
  // Resolves to whether the image is on the clipboard; the camera button shows a check then.
  const copyImage = async (): Promise<boolean> => {
    try {
      const image = await chartImage();
      if (!image) {
        onNotice(t("snapshot.noChart"));
        return false;
      }
      await backend.snapshotCopy(image.png);
      onNotice(t("snapshot.copied"));
      return true;
    } catch (e) {
      console.error("snapshot copy failed", e);
      onNotice(t("snapshot.copyFailed"));
      return false;
    }
  };
  useEffect(() => {
    copyImageRef.current = copyImage;
  });

  const logItem: MenuItem = {
    id: "log",
    label: t("chartMenu.log"),
    checked: priceMode === "log",
    checkbox: true,
    onSelect: pick(() => onLogScale(priceMode !== "log")),
  };

  let chartItems: MenuEntry[] = [];
  if (chartMenu?.kind === "alert") {
    const alertId = chartMenu.id;
    chartItems = [
      {
        id: "remove",
        label: t("alertMenu.remove"),
        icon: Trash2,
        shortcut: deleteKeyLabel(),
        keys: ["Delete", "Backspace"],
        onSelect: () => {
          setChartMenu(null);
          void alerts.state.remove(alertId);
        },
      },
    ];
  } else if (chartMenu?.kind === "price") {
    chartItems = priceItems(chartMenu.instrument, chartMenu.price);
  } else if (chartMenu?.kind === "chart" && chartMenu.area === "axis") {
    const auto = chart?.isAutoScale ?? true;
    chartItems = [
      { id: "autoScale", label: t("chartMenu.autoScale"), checked: auto, checkbox: true, onSelect: pick(() => chart?.setAutoScale(!auto)) },
      logItem,
    ];
  } else if (chartMenu?.kind === "chart") {
    const { instrument, price } = chartMenu;
    const atPrice = instrument && price !== null ? priceItems(instrument, price) : [];
    chartItems = [
      ...atPrice,
      ...(atPrice.length > 0 ? [{ id: "sep-price", separator: true } as const] : []),
      ...VOLUME_MODES.map((mode): MenuItem => ({
        id: `volume-${mode}`,
        label: t(`chartMenu.volume.${mode}`),
        checked: volumeMode === mode,
        onSelect: pick(() => onVolumeMode(mode)),
      })),
      { id: "sep-volume", separator: true },
      {
        id: "legendPrices",
        label: t("settings.chart.legendPrices"),
        checked: legendPrices,
        checkbox: true,
        onSelect: pick(() => onLegendPrices(!legendPrices)),
      },
      {
        id: "legendValues",
        label: t("settings.chart.legendValues"),
        checked: legendValues,
        checkbox: true,
        onSelect: pick(() => onLegendValues(!legendValues)),
      },
      { id: "sep-legend", separator: true },
      logItem,
      { id: "sep-scale", separator: true },
      { id: "copyImage", label: t("chartMenu.copyImage"), icon: Copy, shortcut: altShortcutLabel("C"), onSelect: pick(() => void copyImage()) },
      { id: "saveImage", label: t("chartMenu.saveImage"), icon: ImageDown, onSelect: pick(() => void saveImage()) },
      { id: "sep-image", separator: true },
      { id: "settings", label: t("chartMenu.settings"), icon: Settings, onSelect: pick(onChartSettings) },
    ];
  }

  const openSettings = useCallback((instance: string, row: HTMLElement) => {
    const host = hostRef.current;
    if (!host) return;
    const h = host.getBoundingClientRect();
    const r = row.getBoundingClientRect();
    setSettings({ instance, top: r.top - h.top, bottom: r.bottom - h.top, left: r.left - h.left });
  }, []);
  const closeSettings = useCallback(() => setSettings(null), []);

  // The connection came back: retry a failed request now instead of waiting.
  useEffect(() => {
    if (connection === "connected") void parts?.session.retryNow();
  }, [parts, connection]);

  const sourceLabel = sourceName(source);
  // A synthetic type names itself next to the timeframe, and once says what it means.
  const typeDef = chartTypeDef(chartType);
  const showNotice = typeDef.synthetic && !heikinNoticeSeen;
  const count = chart?.count ?? 0;
  const index = hover ?? (count > 0 ? count - 1 : null);
  const candle = chart && index !== null ? chart.candle(index) : null;
  const prev = chart && index !== null ? chart.candle(index - 1) : null;
  const loading = !state || state.status === "loading";
  const problem = state?.problem ?? null;

  const settingsFor = settings ? ind.instances.find((i) => i.instance === settings.instance) : undefined;
  const settingsInfo = settingsFor ? ind.info(settingsFor.moduleId) : undefined;

  const first = chart && count > 0 ? chart.candle(0) : null;
  const lastBar = chart && count > 0 ? chart.candle(count - 1) : null;
  const range: [number, number] | null = first && lastBar ? [first.time, lastBar.time] : null;

  let banner = null;
  if (problem?.code === "module_off" || (offModule && !state?.replay)) {
    banner = (
      <Banner
        testId="module-off"
        tone="info"
        text={
          !loading && count === 0
            ? t("banner.moduleOffEmpty", { source: moduleTitle(offModule?.id ?? source) })
            : bannerText("module_off", moduleTitle(offModule?.id ?? source), null)
        }
        retryAt={null}
        retryLabel={() => ""}
        action={{ label: t("banner.openSettings"), testId: "module-off-settings", onAction: onModuleSettings }}
      />
    );
  } else if (problem || connection === "offline") {
    const last = chart && count > 0 ? chart.candle(count - 1) : null;
    banner = (
      <Banner
        text={bannerText(
          problem?.code ?? "network",
          sourceLabel,
          last ? formatUtcClock(last.time, Date.now()) : null,
        )}
        retryAt={problem?.retryAt ?? null}
        retryLabel={(n) => t("banner.retry", { n })}
        detail={problem?.message}
      />
    );
  }

  return (
    <>
      {banner}
      {drawingError !== null && (
        <Banner
          testId="drawing-error"
          text={t(drawingError.kind === "load" ? "drawings.loadError" : "drawings.saveError")}
          retryAt={null}
          retryLabel={() => ""}
          detail={drawingError.message}
        />
      )}
      {alerts.state.error !== null && (
        <Banner
          testId="alert-error"
          text={t("alerts.error", { error: alerts.state.error })}
          retryAt={null}
          retryLabel={() => ""}
          dismiss={{ label: t("alerts.errorClose"), onDismiss: () => alerts.state.dismissError() }}
        />
      )}
      {rp.fileError !== null && (
        <Banner
          testId="replay-file-error"
          text={
            rp.fileError.kind === "tooLarge"
              ? t("replay.tooLarge", { mib: MAX_REPLAY_FILE_MIB })
              : t(`replay.file.${rp.fileError.kind}`)
          }
          retryAt={null}
          retryLabel={() => ""}
          detail={rp.fileError.detail}
          dismiss={{ label: t("replay.file.close"), onDismiss: () => rp.dismissFileError() }}
        />
      )}
      {/* One banner at a time: a message newer than the agent's status (an agent event clears it) shows instead. */}
      {rp.error !== null ? (
        <Banner
          testId="replay-error"
          text={t("replay.error", { error: rp.error })}
          retryAt={null}
          retryLabel={() => ""}
          detail={rp.error}
        />
      ) : rp.cancelNotice !== null ? (
        <Banner
          testId="replay-cancel-notice"
          tone="info"
          text={cancelNoticeText(rp.cancelNotice)}
          retryAt={null}
          retryLabel={() => ""}
          dismiss={{ label: t("replay.cancelled.close"), onDismiss: () => rp.dismissCancelNotice() }}
        />
      ) : rp.notice !== null ? (
        <Banner
          testId="agent-notice"
          text={t(rp.notice.review ? "review.lowerTf" : "agent.lowerTf", { base: tfLabel(rp.notice.base) })}
          retryAt={null}
          retryLabel={() => ""}
        />
      ) : (
        rp.agentStatus !== null && (
          <Banner
            testId="agent-status"
            tone={rp.agentStatus.kind === "ended" ? "info" : "warning"}
            text={agentStatusText(rp.agentStatus)}
            detail={rp.agentStatus.kind === "failed" ? rp.agentStatus.message || undefined : undefined}
            retryAt={null}
            retryLabel={() => ""}
          />
        )
      )}
      <div
        ref={hostRef}
        data-testid="chart"
        data-replay={rp.phase}
        style={{ position: "relative", flex: 1, minWidth: 0, minHeight: 0, overflow: "hidden", background: theme.bg }}
      >
        <Legend
          symbol={symbol}
          subtitle={`${tfLabel(tf)} · ${sourceLabel}${typeDef.synthetic ? ` · ${t(typeDef.labelKey)}` : ""}`}
          dataSymbol={state?.instrument?.id.symbol ?? ""}
          candle={loading ? null : candle}
          prevClose={loading ? null : (prev?.close ?? null)}
          priceScale={state?.instrument?.priceScale ?? 0}
          qtyScale={state?.instrument?.qtyScale ?? 0}
          theme={theme}
          prices={legendPrices}
          notice={
            showNotice && (
              <div className="chart-notice" data-testid="heikin-notice">
                <span>{t("chartType.heikin.notice")}</span>
                <button type="button" className="text-button" data-testid="heikin-notice-dismiss" onClick={onHeikinNoticeSeen}>
                  {t("chartType.heikin.dismiss")}
                </button>
              </div>
            )
          }
        />
        <IndicatorLegend
          state={ind}
          values={chart && index !== null ? chart.indicatorValues(index) : NO_VALUES}
          theme={theme}
          priceScale={priceScale}
          hostHeight={hostHeight}
          prices={legendPrices}
          showValues={legendValues}
          below={showNotice ? NOTICE_HEIGHT : 0}
          volumeHidden={volumeMode === "hidden"}
          volume={
            volumeMode === "pane" && (
              <span>
                <span style={{ color: theme.muted }}>{t("volume.legend")} </span>
                <span style={{ color: theme.fg }}>
                  {candle && !loading ? trimZeros(formatPrice(candle.volume, state?.instrument?.qtyScale ?? 0)) : ""}
                </span>
              </span>
            )
          }
          onSettings={openSettings}
        />
        {settingsFor && settingsInfo && settings && (
          <IndicatorSettings
            key={settings.instance}
            state={ind}
            instance={settingsFor}
            info={settingsInfo}
            palette={theme.indicatorPalette}
            log={ind.result(settings.instance)?.computed?.log ?? ""}
            anchor={settings}
            hostHeight={hostHeight}
            onClose={closeSettings}
          />
        )}
        {textEdit && (
          <NoteEditor
            key={`${textEdit.id}/${textEdit.isNew}`}
            edit={textEdit}
            hostWidth={hostWidth}
            hostHeight={hostHeight}
            onSave={saveText}
            onCancel={cancelText}
            onDelete={deleteText}
          />
        )}
        {styleEdit && (
          <DrawingStyle
            key={styleEdit.drawing.id}
            edit={styleEdit}
            alert={lineAlert}
            palette={theme.indicatorPalette}
            hostWidth={hostWidth}
            hostHeight={hostHeight}
            onChange={restyle}
            onDelete={deleteStyled}
            onClose={closeStyle}
            onEditText={editStyledText}
            logScale={priceMode === "log"}
            logHint={logLineHint}
            onLogHint={onLogLineHint}
          />
        )}
        {menuEdit && (
          <Menu
            key={`${menuEdit.ids.join(",")}@${menuEdit.x},${menuEdit.y}`}
            items={menuItems}
            label={t("drawingMenu.label")}
            testId="drawing-menu"
            x={menuEdit.x}
            y={menuEdit.y}
            width={hostWidth}
            height={hostHeight}
            onClose={closeMenu}
          />
        )}
        {chartMenu && chartItems.length > 0 && (
          <Menu
            key={chartMenu.n}
            items={chartItems}
            {...menuName(chartMenu)}
            x={chartMenu.x}
            y={chartMenu.y}
            width={hostWidth}
            height={hostHeight}
            onClose={closeChartMenu}
          />
        )}
        {rp.confirming === "stopWatching" && (
          <Confirm
            title={t("agent.stop.title")}
            text={t("agent.stop.text")}
            ok={t("agent.stop.ok")}
            cancel={t("replay.cancel")}
            testId="agent-stop-confirm"
            onAnswer={answerStopWatching}
          />
        )}
        {deleteQuestion && (
          <Confirm
            title={deleteQuestion.count === 1 ? t("drawingDelete.one") : t("drawingDelete.many", { n: deleteQuestion.count })}
            text={
              deleteQuestion.count === 1 ? t("drawingDelete.alertOne") : t("drawingDelete.alertMany", { n: deleteQuestion.alerts })
            }
            ok={t("drawingDelete.ok")}
            cancel={t("drawingDelete.cancel")}
            testId="drawing-delete-confirm"
            onAnswer={answerDelete}
          />
        )}
        {drawings.state.selectionCount > 1 && (
          <div className="selection-count" data-testid="selection-count">
            {t("drawings.selected", { n: drawings.state.selectionCount })}
          </div>
        )}
        {marksHover && <MarksTip hover={marksHover} width={hostWidth} height={hostHeight} />}
        {loading && <Loading symbol={symbol} tf={tfLabel(tf)} source={sourceLabel} />}
      </div>
      {replayView && rp.noteLine && <NoteLine note={rp.noteLine} />}
      {replayView && <PastStrip replay={rp} />}
      {rp.phase !== "off" && <ReplayBar replay={rp} range={range} onDate={pickByDate} instrument={state?.instrument ?? null} />}
      {replayView && <ReplayStats replay={rp} onNote={showNote} />}
    </>
  );
}
