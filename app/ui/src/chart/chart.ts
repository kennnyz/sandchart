import type { Alert, CandleColumns, Candles, Drawing, DrawingBody, Instrument, LiveCandle, PositionOutcome, TimeframeCode } from "../backend/types";
import { AlertLevelLayer } from "./alerts";
import { chartDebug } from "./debug";
import { Coords, MAX_TICKS, type Ohlc, type Step } from "./drawings/geometry";
import {
  DrawingLayer,
  type DrawingCommand,
  type MenuAction,
  type MenuEdit,
  type StyleAction,
  type StyleEdit,
  type TextEdit,
  type TextResult,
} from "./drawings/layer";
import { cmdHeld, macContextClick } from "./drawings/keys";
import type { Box, ToolId } from "./drawings/registry";
import type { DrawingChange } from "./drawings/state";
import { alignOffset, hasOwnPane, layoutPanes, overlayRange, paneRange, seriesValues, type IndicatorLayer } from "./indicators";
import { draw, drawCountdown, drawingTag, drawingTimeTag, drawOverlay, drawPriceTags, plotSize, priceAxisWidth, RenderBuffers, type Crosshair, type FrameInput, type PriceTag, type Series } from "./render";
import { onPlus, paintPlus, plusX } from "./plus";
import type { IndicatorFrame } from "./renderIndicators";
import { recordPills } from "./drawings/label";
import { AGENT_SLOT, MarksLayer, type ChartMarks, type MarksHover } from "./marks";
import { drawingCut, ReplayLayer, snapStart, type ReplayAction, type ReplayMarks } from "./replay";
import { autoscale, PriceScale, type PriceScaleMode } from "./scale";
import { AXIS_FONT, PRICE_AXIS_WIDTH, VOLUME_HEIGHT, type ChartTheme } from "./theme";
import { now } from "../clock";
import { BRAND_HEIGHT, paintBrand, paintLegend, SNAPSHOT_FONTS, snapshotScale, type SnapshotOptions } from "./snapshot";
import { closeTime } from "../timeframes";
import { chartType, type ChartTypeDef, type ChartTypeId } from "./types/registry";
import type { VolumeMode } from "./volume";
import { gestureZoomFactor, indexToX, panBy, visibleRange, xToIndex, zoomAt, type Viewport } from "./viewport";

const DEFAULT_BAR_WIDTH = 8;
/** Empty bars between the last candle and the price axis after a reset. */
const RIGHT_MARGIN_BARS = 5;
/** In a replay: room right of the cut for the open trade's zone, labels and R. */
const REPLAY_MARGIN_BARS = 24;
/** `onNeedOlder` fires when the left edge is this close to the first candle. */
const NEED_OLDER_BARS = 100;
/** Bars that must stay on screen at either edge while panning. */
const KEEP_VISIBLE_BARS = 5;
const MINUTE = 60_000;

/** Bar duration of every timeframe, to recover the timeframe from the data. */
const TF_STEPS: [TimeframeCode, number][] = [
  ["1m", MINUTE], ["3m", 3 * MINUTE], ["5m", 5 * MINUTE], ["15m", 15 * MINUTE], ["30m", 30 * MINUTE],
  ["1h", 60 * MINUTE], ["2h", 120 * MINUTE], ["4h", 240 * MINUTE], ["6h", 360 * MINUTE],
  ["8h", 480 * MINUTE], ["12h", 720 * MINUTE], ["1d", 1440 * MINUTE], ["3d", 4320 * MINUTE],
  ["1w", 10_080 * MINUTE], ["1M", 43_200 * MINUTE],
];

const STEP_MS = new Map(TF_STEPS);

function inferTimeframe(s: Series): TimeframeCode {
  if (s.count < 2) return "1h";
  let step = Infinity;
  // The smallest of the last few gaps: a missing bar must not double the step.
  for (let i = Math.max(1, s.count - 5); i < s.count; i++) step = Math.min(step, s.time[i]! - s.time[i - 1]!);
  let best: TimeframeCode = "1h";
  let bestDiff = Infinity;
  for (const [code, ms] of TF_STEPS) {
    const diff = Math.abs(Math.log(step / ms));
    if (diff < bestDiff) {
      bestDiff = diff;
      best = code;
    }
  }
  return best;
}

function emptySeries(capacity: number): Series {
  return {
    time: new Float64Array(capacity),
    open: new Float64Array(capacity),
    high: new Float64Array(capacity),
    low: new Float64Array(capacity),
    close: new Float64Array(capacity),
    volume: new Float64Array(capacity),
    count: 0,
  };
}

/** Every price of a bar is its close: what a line or an area draws. */
function closes(s: Series): Ohlc {
  return { open: s.close, high: s.close, low: s.close, close: s.close };
}

const KEYS = ["time", "open", "high", "low", "close", "volume"] as const;
const NO_BARS = new Float64Array(0);
const NO_TICKS: number[] = [];
const PANE_PADDING = 0.08;

/** WebKit's non-standard GestureEvent (trackpad pinch in Safari / WKWebView). */
interface GestureEventLike extends UIEvent {
  readonly scale: number;
  readonly clientX: number;
  readonly clientY: number;
}

/** The "+" at the crosshair price was pressed: the pair, the price in ticks, and where (CSS px of the chart). */
export interface PriceMenuAt {
  instrument: Instrument;
  price: number;
  x: number;
  y: number;
}

/**
 * A right click on empty chart space (`plot`, with the price under it on the price plot, else
 * null) or on the price axis (`axis`): where, in CSS px of the chart.
 */
export interface ChartMenuAt {
  area: "plot" | "axis";
  instrument: Instrument | null;
  price: number | null;
  x: number;
  y: number;
}

/** A right click on a price alert's level: the alert, and where (CSS px of the chart). */
export interface AlertMenuAt {
  id: string;
  x: number;
  y: number;
}

/**
 * A press being dragged. `startY`: where it began. `pick`: where a press began while a replay
 * start is picked; it picks the bar on release unless the pointer moved `PICK_SLOP` px or more (a pan).
 */
type Drag = {
  kind: "pan" | "price" | "drawing" | "replay" | "alert";
  pointerId: number;
  lastX: number;
  lastY: number;
  startY: number;
  pick?: { x: number; y: number } | null;
  /** Where a pan began: a release there (within PICK_SLOP) on a note marker picks that note. */
  from?: { x: number; y: number };
};

/** A press that moves this far (CSS px) before release pans instead of picking a replay start. */
export const PICK_SLOP = 4;

/** A pan turns autoscale off once the press has moved this far (CSS px) up or down. */
export const PAN_FREEZE_SLOP = 6;

/**
 * Candlestick chart on two stacked Canvas 2D layers: main pane, price axis on the right,
 * time axis at the bottom. The opaque base layer holds everything that depends on data,
 * view and theme; the transparent overlay above it holds the crosshair, so a mouse move
 * redraws only the overlay. Draws on requestAnimationFrame only when something changed.
 */
export class Chart {
  /** Base layer; it also takes every pointer event (the overlay lets them through). */
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D;
  private readonly overlay: HTMLCanvasElement;
  private readonly octx: CanvasRenderingContext2D;
  private readonly buffers = new RenderBuffers();
  private readonly resizeObserver: ResizeObserver;
  private series = emptySeries(0);
  /** What the chart type draws: `series` itself, or a series derived from it. */
  private shown = this.series;
  private type: ChartTypeDef = chartType("candles");
  private volumeMode: VolumeMode = "overlay";
  /** Formats the time left until the last candle closes; null shows no countdown. */
  private countdown: ((ms: number) => string) | null = null;
  private countdownTimer = 0;
  /** The base frame left room for the countdown under the last price. */
  private countdownShown = false;
  private instrument: Instrument | null = null;
  private tf: TimeframeCode = "1h";
  private atHistoryStart = false;
  private olderPending = false;
  private view: Viewport = { barWidth: DEFAULT_BAR_WIDTH, rightIndex: 0 };
  private mode: PriceScaleMode = "linear";
  private autoScale = true;
  /** Price range while autoscale is off. */
  private manualRange: [number, number] = [0, 1];
  private width = 0;
  private height = 0;
  /** Price axis width in CSS px: PRICE_AXIS_WIDTH or wider to fit the labels. */
  private axisWidth = PRICE_AXIS_WIDTH;
  private dpr = 1;
  private frame = 0;
  private baseDirty = false;
  private overlayDirty = false;
  /** Input of the last base frame; the overlay draws against it. */
  private lastFrame: FrameInput | null = null;
  private readonly crosshair: Crosshair = { x: 0, y: 0, index: null };
  private mouse: { x: number; y: number } | null = null;
  private drag: Drag | null = null;
  private crosshairIndex: number | null = null;
  private needOlderCb: (() => void) | null = null;
  private crosshairCb: ((index: number | null) => void) | null = null;
  private historyLabel: ((firstTime: number) => [string, string]) | null = null;
  private destroyed = false;
  /** WebKit gesture events exist (macOS WKWebView); Chromium and WebView2 send ctrl+wheel. */
  private readonly hasGestures = "ongesturestart" in window;
  private gestureScale = 1;
  private gestureActive = false;
  /** Indicator layers and own panes, updated in place every frame. */
  private readonly ind: IndicatorFrame = { layers: [], offsets: [], tickMul: 1, priceH: 0, panes: [] };
  /** Plot height `ind.priceH` and the pane rows were laid out for; -1 forces a new layout. */
  private layoutH = -1;
  private drawingCommitCb: ((step: DrawingChange[]) => void) | null = null;
  private drawingToolCb: ((id: ToolId | null) => void) | null = null;
  private drawingTextCb: ((edit: TextEdit | null) => void) | null = null;
  private drawingStyleCb: ((edit: StyleEdit | null) => void) | null = null;
  private drawingMenuCb: ((edit: MenuEdit | null) => void) | null = null;
  private drawingConfirmDeleteCb: ((ids: readonly string[], go: () => void) => boolean) | null = null;
  private drawingSelectionCb: ((count: number) => void) | null = null;
  /** A replay's trades, lines and cut; its lines' × and drags come before drawings for input. */
  private readonly replay = new ReplayLayer();
  /** A replay's marks (the agent's drawings and notes): painted only, never input. */
  private readonly marks = new MarksLayer();
  private marksHoverCb: ((h: MarksHover | null) => void) | null = null;
  private marksHoverKey = "";
  private noteClickCb: ((time: number) => void) | null = null;
  private replayOn = false;
  private replayActionCb: ((a: ReplayAction) => Promise<boolean>) | null = null;
  /** While a replay start is picked: called with the open time of the clicked bar. */
  private pickCb: ((time: number) => void) | null = null;
  /** Active price alerts of the pair, on the base layer; a press on one selects it. */
  private readonly alertLevels = new AlertLevelLayer();
  private alertClickCb: ((id: string) => void) | null = null;
  private alertMenuCb: ((at: AlertMenuAt) => void) | null = null;
  private alertMoveCb: ((id: string, price: number) => Promise<void>) | null = null;
  /** While set, a round "+" at the left edge of the crosshair price label opens a menu at that price. */
  private priceMenuCb: ((at: PriceMenuAt) => void) | null = null;
  private chartMenuCb: ((at: ChartMenuAt) => void) | null = null;
  /** Drawings: painted on both layers, and first in line for pointer input on the price plot. */
  private readonly drawings = new DrawingLayer({
    invalidate: () => this.invalidate(),
    invalidateOverlay: () => this.invalidateOverlay(),
    commit: (step) => this.drawingCommitCb?.(step),
    tool: (k) => this.drawingToolCb?.(k),
    text: (e) => this.drawingTextCb?.(e),
    style: (e) => this.drawingStyleCb?.(e),
    menu: (e) => this.drawingMenuCb?.(e),
    confirmDelete: (ids, go) => this.drawingConfirmDeleteCb?.(ids, go) ?? false,
    selection: (n) => this.drawingSelectionCb?.(n),
  });

  constructor(
    private readonly host: HTMLElement,
    private theme: ChartTheme,
  ) {
    this.canvas = document.createElement("canvas");
    this.canvas.style.cssText = "position:absolute;inset:0;width:100%;height:100%;display:block;touch-action:none";
    this.canvas.style.cursor = "crosshair";
    host.appendChild(this.canvas);
    const ctx = this.canvas.getContext("2d", { alpha: false });
    if (!ctx) throw new Error("Canvas 2D is not available");
    this.ctx = ctx;
    this.overlay = document.createElement("canvas");
    this.overlay.style.cssText = "position:absolute;inset:0;width:100%;height:100%;display:block;pointer-events:none";
    host.appendChild(this.overlay);
    const octx = this.overlay.getContext("2d");
    if (!octx) throw new Error("Canvas 2D is not available");
    this.octx = octx;

    this.canvas.addEventListener("pointerdown", this.onPointerDown);
    this.canvas.addEventListener("pointermove", this.onPointerMove);
    this.canvas.addEventListener("pointerup", this.onPointerUp);
    this.canvas.addEventListener("pointercancel", this.onPointerUp);
    this.canvas.addEventListener("pointerleave", this.onPointerLeave);
    this.canvas.addEventListener("wheel", this.onWheel, { passive: false });
    this.canvas.addEventListener("dblclick", this.onDoubleClick);
    this.canvas.addEventListener("contextmenu", this.onContextMenu);
    if (this.hasGestures) {
      this.canvas.addEventListener("gesturestart", this.onGestureStart);
      this.canvas.addEventListener("gesturechange", this.onGestureChange);
      this.canvas.addEventListener("gestureend", this.onGestureEnd);
    }
    window.addEventListener("keydown", this.onModifier);
    window.addEventListener("keyup", this.onModifier);
    window.addEventListener("blur", this.onBlur);
    this.resizeObserver = new ResizeObserver(() => this.resize());
    this.resizeObserver.observe(host);
    this.resize();
    // Canvas text does not make the browser load a web font by itself, and
    // `document.fonts.ready` can resolve before the axis font was ever requested.
    // Ask for it explicitly, then re-measure the axis from scratch: labels drawn
    // with a fallback font have a different width.
    void document.fonts
      ?.load(AXIS_FONT)
      .catch(() => undefined)
      .then(() => {
        if (this.destroyed) return;
        this.axisWidth = PRICE_AXIS_WIDTH;
        this.invalidate();
      });
  }

  // ---- Public API ----

  setData(c: Candles): void {
    const n = c.time.length;
    const s = emptySeries(n + 1024);
    for (const k of KEYS) s[k].set(c[k]);
    s.count = n;
    this.series = s;
    this.rebuildShown(0);
    this.instrument = c.instrument;
    this.drawings.setOwner({ instrument: c.instrument.id, priceScale: c.instrument.priceScale });
    this.tf = inferTimeframe(s);
    // New bars: the next replay marks make room right of the cut again.
    this.replayOn = false;
    this.atHistoryStart = c.atHistoryStart || n === 0;
    this.olderPending = false;
    this.axisWidth = PRICE_AXIS_WIDTH;
    this.resetView();
  }

  /** Drops every candle: an empty plot until the next `setData`. */
  clear(): void {
    this.series = emptySeries(0);
    this.rebuildShown(0);
    this.instrument = null;
    this.drawings.setOwner(null);
    this.atHistoryStart = false;
    this.olderPending = false;
    this.axisWidth = PRICE_AXIS_WIDTH;
    this.resetView();
  }

  /**
   * Ends an older-page request that failed: `onNeedOlder` fires again right away if
   * the view still needs older candles. Until this call the chart does not ask again.
   */
  releaseOlder(): void {
    this.olderPending = false;
    this.checkNeedOlder();
  }

  /** Text of the start-of-history marker (two lines) for the time of the first candle. */
  setHistoryLabel(fn: ((firstTime: number) => [string, string]) | null): void {
    this.historyLabel = fn;
    this.invalidate();
  }

  /** Adds older candles in front; the view stays on the same bars. */
  prependData(c: Candles): void {
    this.olderPending = false;
    if (c.atHistoryStart) this.atHistoryStart = true;
    const old = this.series;
    const firstTime = old.count > 0 ? old.time[0]! : Infinity;
    let n = 0;
    while (n < c.time.length && c.time[n]! < firstTime) n++;
    if (n === 0) {
      // Nothing older came back: this is the start of history.
      this.atHistoryStart = true;
      this.invalidate();
      return;
    }
    const s = emptySeries(old.count + n + 1024);
    for (const k of KEYS) {
      s[k].set((c[k] as CandleColumns[typeof k]).slice(0, n));
      s[k].set(old[k].subarray(0, old.count), n);
    }
    s.count = old.count + n;
    this.series = s;
    this.rebuildShown(0);
    if (old.count < 2) this.tf = inferTimeframe(s);
    this.view = { barWidth: this.view.barWidth, rightIndex: this.view.rightIndex + n };
    this.afterViewChange();
  }

  /** Applies a live bar: replaces the last candle or appends a newer one. */
  updateLast(c: LiveCandle): void {
    const s = this.series;
    if (s.count === 0) return;
    const lastTime = s.time[s.count - 1]!;
    if (c.time < lastTime) return;
    if (c.time > lastTime) {
      if (s.count === s.time.length) this.grow();
      const following = this.view.rightIndex >= this.series.count - 1;
      this.series.count++;
      if (following) this.view = { barWidth: this.view.barWidth, rightIndex: this.view.rightIndex + 1 };
    }
    const t = this.series;
    const i = t.count - 1;
    t.time[i] = c.time;
    t.open[i] = c.open;
    t.high[i] = c.high;
    t.low[i] = c.low;
    t.close[i] = c.close;
    t.volume[i] = c.volume;
    this.rebuildShown(i);
    this.afterViewChange();
  }

  /** How the bars are drawn; prices everywhere else stay the real ones. */
  setChartType(id: ChartTypeId): void {
    const next = chartType(id);
    if (next === this.type) return;
    this.type = next;
    this.rebuildShown(0);
    this.invalidate();
  }

  /**
   * A countdown to the close of the last candle under the last price, by `now()`, or none.
   * The overlay is drawn once a second on the whole second while the window is visible.
   */
  setCountdown(format: ((ms: number) => string) | null): void {
    if (format === this.countdown) return;
    const was = this.countdown !== null;
    this.countdown = format;
    if (was !== (format !== null)) {
      if (format) document.addEventListener("visibilitychange", this.onVisibility);
      else document.removeEventListener("visibilitychange", this.onVisibility);
    }
    this.scheduleCountdown();
    this.invalidate();
  }

  private readonly onVisibility = (): void => {
    this.scheduleCountdown();
    if (!document.hidden) this.invalidateOverlay();
  };

  private scheduleCountdown(): void {
    clearTimeout(this.countdownTimer);
    this.countdownTimer = 0;
    if (!this.countdown || this.destroyed || document.hidden) return;
    this.countdownTimer = window.setTimeout(() => {
      // Past the close the label loses its second line until the next candle comes.
      if ((this.countdownLeft() !== null) !== this.countdownShown) this.invalidate();
      else if (this.countdownShown) this.invalidateOverlay();
      this.scheduleCountdown();
    }, 1000 - (now() % 1000));
  }

  /** Milliseconds until the last candle closes, or null: no countdown, no candle, or past its close. */
  private countdownLeft(): number | null {
    const s = this.series;
    if (!this.countdown || s.count === 0) return null;
    const left = closeTime(this.tf, s.time[s.count - 1]!) - now();
    return left > 0 ? left : null;
  }

  /** Volume over the price, in a pane of its own under it, or not drawn; the legend keeps it. */
  setVolume(mode: VolumeMode): void {
    if (mode === this.volumeMode) return;
    this.volumeMode = mode;
    this.layoutH = -1;
    this.afterViewChange();
  }

  setPriceMode(m: PriceScaleMode): void {
    if (m === this.mode) return;
    this.mode = m;
    this.autoScale = true;
    this.invalidate();
  }

  /**
   * Indicator layers to draw, in order; `priceScale` is the instrument's, so that a
   * `pane: price` value times `10 ** priceScale` is in price ticks. Each layer with an
   * own-pane series (and no error) gets its own pane under the price plot.
   */
  setIndicators(layers: IndicatorLayer[], priceScale: number): void {
    const ind = this.ind;
    ind.layers = layers;
    ind.tickMul = 10 ** priceScale;
    ind.offsets = layers.map(() => null);
    ind.panes = [];
    layers.forEach((l, i) => {
      if (hasOwnPane(l)) ind.panes.push({ layer: i, top: 0, height: 0, scale: null, ticks: NO_TICKS });
    });
    this.layoutH = -1;
    this.afterViewChange();
  }

  /**
   * Values of every aligned layer at chart bar `index`, for the legend: instance to
   * series id to value. Non-finite values are left out, so an instance can map to an
   * empty map; a layer without a result or not aligned with the bars is missing.
   */
  indicatorValues(index: number): Map<string, Map<string, number>> {
    const out = new Map<string, Map<string, number>>();
    const s = this.series;
    if (index < 0 || index >= s.count) return out;
    for (const layer of this.ind.layers) {
      const c = layer.computed;
      if (!c || layer.error !== null) continue;
      const offset = alignOffset(s.time, s.count, c.firstTime);
      if (offset === null) continue;
      const k = index - offset;
      const values = new Map<string, number>();
      for (const spec of layer.meta.series) {
        const v = k >= 0 ? seriesValues(c, spec.id)?.[k] : undefined;
        if (v !== undefined && Number.isFinite(v)) values.set(spec.id, v);
      }
      out.set(layer.instance, values);
    }
    return out;
  }

  setTheme(t: ChartTheme): void {
    this.theme = t;
    this.invalidate();
  }

  resetView(): void {
    this.view = { barWidth: DEFAULT_BAR_WIDTH, rightIndex: this.series.count - 1 + RIGHT_MARGIN_BARS };
    this.autoScale = true;
    this.afterViewChange();
  }

  onNeedOlder(cb: () => void): void {
    this.needOlderCb = cb;
    this.checkNeedOlder();
  }

  onCrosshair(cb: (index: number | null) => void): void {
    this.crosshairCb = cb;
  }

  /** The pair and the price in whole ticks under the mouse on the price plot; null elsewhere. */
  crosshairPrice(): { instrument: Instrument; price: number } | null {
    const m = this.mouse;
    if (!m || !this.instrument || this.drag || !this.inPricePlot(m)) return null;
    const price = this.priceAt(m.y);
    return price === null ? null : { instrument: this.instrument, price };
  }

  /** The drawings of the instrument on the chart; selection and undo history start over. */
  setDrawings(list: Drawing[]): void {
    this.drawings.setDrawings(list);
  }

  /** Whether placed and dragged points snap to bar prices (⌘ or Ctrl inverts it per move). */
  setDrawingMagnet(on: boolean): void {
    this.drawings.setMagnet(on);
  }

  /** Picks the tool the next clicks on the price plot place, or none. */
  setDrawingTool(id: ToolId | null): void {
    this.drawings.setTool(id);
  }

  /** Engine outcomes of the positions by drawing id; a position without one shows none. */
  /** The engine stored `sent` as `saved` (rescaled to a new price scale). */
  drawingStored(sent: Drawing, saved: Drawing): void {
    this.drawings.stored(sent, saved);
  }

  setPositionOutcomes(outcomes: ReadonlyMap<string, PositionOutcome>): void {
    this.drawings.setOutcomes(outcomes);
  }

  /** The text editor of a drawing opens (where, in CSS px of the chart) or closes (null). */
  onDrawingText(cb: ((edit: TextEdit | null) => void) | null): void {
    this.drawingTextCb = cb;
  }

  /** Closes the open text editor: save with the text, delete the drawing, or cancel (null). */
  finishDrawingText(result: TextResult): void {
    this.drawings.finishText(result);
  }

  /** The style popover of a drawing opens or shows a change (where, in CSS px of the chart), or closes (null). */
  onDrawingStyle(cb: ((edit: StyleEdit | null) => void) | null): void {
    this.drawingStyleCb = cb;
  }

  /** Changes or deletes the drawing of the open style popover, or closes it (null). */
  drawingStyle(action: StyleAction): void {
    this.drawings.styleAction(action);
  }

  /** The context menu of the selected drawings opens (where, in CSS px of the chart) or closes (null). */
  /** How many drawings are selected, called when it changes. */
  onDrawingSelection(cb: ((count: number) => void) | null): void {
    this.drawingSelectionCb = cb;
  }

  /** Deleting drawings may ask first: `cb` returns true when it asks, and calls `go` on a yes. */
  onDrawingConfirmDelete(cb: ((ids: readonly string[], go: () => void) => boolean) | null): void {
    this.drawingConfirmDeleteCb = cb;
  }

  onDrawingMenu(cb: ((edit: MenuEdit | null) => void) | null): void {
    this.drawingMenuCb = cb;
  }

  /** Runs a context menu item on the drawings it opened for, or closes it (null). */
  drawingMenu(action: MenuAction): void {
    this.drawings.menuAction(action);
  }

  /** Shows every drawing hidden one by one again, as one undo step. */
  showHiddenDrawings(): void {
    this.drawings.showHidden();
  }

  /** Hide all drawings for this session (painting and hit-testing), or show them again. */
  /** Ids of the drawings that have an active alert: they get a bell tag. */
  setDrawingAlerts(ids: ReadonlySet<string>): void {
    this.drawings.setAlerted(ids);
  }

  setDrawingsHidden(on: boolean): void {
    this.drawings.setHiddenAll(on);
    // The agent's drawings too (its notes stay).
    this.marks.setHidden(on);
    this.invalidate();
  }

  /** Undo, redo, delete the selection, cancel, arm the ruler, or edit the text of the selection; false when there was nothing to do. */
  drawingCommand(cmd: DrawingCommand): boolean {
    return this.drawings.command(cmd);
  }

  /** Every change of a drawing by the user, undo and redo included, to be stored. */
  onDrawingCommit(cb: ((step: DrawingChange[]) => void) | null): void {
    this.drawingCommitCb = cb;
  }

  /** The active tool changed on the chart (placed, cancelled). */
  onDrawingTool(cb: ((id: ToolId | null) => void) | null): void {
    this.drawingToolCb = cb;
  }

  /** Every alert; the active price alerts of the chart's pair are drawn as levels. */
  setAlerts(alerts: readonly Alert[]): void {
    this.alertLevels.set(alerts);
    this.invalidate();
  }

  /** A press on an alert level: called with the alert's id. */
  onAlertClick(cb: ((id: string) => void) | null): void {
    this.alertClickCb = cb;
  }

  /**
   * An alert level was dragged to `price` ticks (at the chart instrument's scale); the level stays
   * there until the returned promise settles and the alerts come back. Without it levels do not drag.
   */
  onAlertMove(cb: ((id: string, price: number) => Promise<void>) | null): void {
    this.alertMoveCb = cb;
  }

  /** A right click on an alert level (and on no drawing): called with the alert and where. */
  onAlertMenu(cb: ((at: AlertMenuAt) => void) | null): void {
    this.alertMenuCb = cb;
  }

  /** Shows the "+" at the crosshair price while set; a press on it calls `cb` instead of panning or drawing. */
  onPriceMenu(cb: ((at: PriceMenuAt) => void) | null): void {
    this.priceMenuCb = cb;
    this.invalidateOverlay();
  }

  /** A right click on empty chart space or on the price axis: called with where, and the price there. */
  onChartMenu(cb: ((at: ChartMenuAt) => void) | null): void {
    this.chartMenuCb = cb;
  }

  /** The price range follows the visible bars (on), or stays where it is now (off). */
  setAutoScale(on: boolean): void {
    if (on === this.autoScale) return;
    if (on) this.autoScale = true;
    else this.freezeScale(this.priceH());
    this.invalidate();
  }

  get isAutoScale(): boolean {
    return this.autoScale;
  }

  /** Stores a whole drawing of the chart's pair (from a menu), selected; the tool is put down. */
  addDrawing(body: DrawingBody): void {
    this.drawings.add(body);
  }

  /** A replay's trades and where its revealed bars end, or none. */
  setReplay(m: ReplayMarks | null): void {
    const entering = m !== null && !this.replayOn;
    this.replayOn = m !== null;
    this.replay.set(m);
    // No drawing anchored at or after the cut gives a later bar away, until the chart is live again.
    this.drawings.setCut(drawingCut(m));
    // Entering a replay on the last bar: leave room for the trade right of the cut. New bars keep it.
    if (entering && this.view.rightIndex >= this.series.count - 1) {
      this.view = { barWidth: this.view.barWidth, rightIndex: this.series.count - 1 + REPLAY_MARGIN_BARS };
      this.afterViewChange();
      return;
    }
    this.invalidate();
  }

  /** A replay's marks at the shown cut, or none; the base layer is painted again only when they change. */
  setMarks(m: ChartMarks | null): void {
    this.marks.set(m);
    this.invalidate();
  }

  /** The HTML legend's box over the plot (CSS px): the marks are not drawn in it and their labels keep out of it. */
  setMarksLegend(b: Box | null): void {
    if (this.marks.setLegend(b)) this.invalidate();
  }

  /** Called with the time of the newest note of a marker clicked on the chart. */
  onNoteClick(cb: ((time: number) => void) | null): void {
    this.noteClickCb = cb;
  }

  /** Called with what of the marks is under the pointer (for a tooltip), and null when nothing is; display only. */
  onMarksHover(cb: ((h: MarksHover | null) => void) | null): void {
    this.marksHoverCb = cb;
  }

  private reportMarksHover(h: MarksHover | null): void {
    // A drawing's tip follows the pointer along its line; a bar's notes tip stays on the marker.
    const key =
      h === null ? "" : h.kind === "notes" ? `n${h.x},${h.y},${h.notes.map((n) => n.time).join(",")}` : `d${h.id}@${Math.round(h.x)},${Math.round(h.y)}`;
    if (key === this.marksHoverKey) return;
    this.marksHoverKey = key;
    this.marksHoverCb?.(h);
  }

  /** Puts the bar holding `t` in the middle of the plot (a note picked in the results). */
  showTime(t: number): void {
    const s = this.series;
    if (s.count === 0) return;
    let lo = 0;
    let hi = s.count - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (s.time[mid]! <= t) lo = mid;
      else hi = mid - 1;
    }
    const { plotW } = this.plot();
    this.view = { barWidth: this.view.barWidth, rightIndex: lo + plotW / this.view.barWidth / 2 };
    this.afterViewChange();
  }

  /** A replay line's × was pressed, or a line was dragged and dropped: what the session is asked to do. */
  onReplayAction(cb: ((a: ReplayAction) => Promise<boolean>) | null): void {
    this.replayActionCb = cb;
  }

  /**
   * Picks a replay start: while set, the bar under the mouse is marked and a click on it
   * calls `cb` with its open time instead of panning or drawing. Null ends it.
   */
  setPick(cb: ((time: number) => void) | null): void {
    this.pickCb = cb;
    this.canvas.style.cursor = "crosshair";
    this.invalidateOverlay();
  }

  /** Open time of the first loaded bar at or after `t`, for a replay start picked by date. */
  barAtOrAfter(t: number): number | null {
    return snapStart(this.series.time, this.series.count, t);
  }

  /** High and low of what is drawn at each bar, for marks placed above and below it. */
  private extentOf(): Ohlc {
    return this.type.extent === "bar" ? this.shown : closes(this.series);
  }

  /** Price axis width in CSS px. */
  get priceAxisWidth(): number {
    return this.axisWidth;
  }

  /** Candle `index` of the current series (indices shift by the size of every prepend). */
  candle(index: number): LiveCandle | null {
    const s = this.series;
    if (index < 0 || index >= s.count) return null;
    return {
      time: s.time[index]!,
      open: s.open[index]!,
      high: s.high[index]!,
      low: s.low[index]!,
      close: s.close[index]!,
      volume: s.volume[index]!,
      closed: index < s.count - 1,
    };
  }

  get count(): number {
    return this.series.count;
  }

  destroy(): void {
    this.destroyed = true;
    cancelAnimationFrame(this.frame);
    clearTimeout(this.countdownTimer);
    document.removeEventListener("visibilitychange", this.onVisibility);
    this.resizeObserver.disconnect();
    window.removeEventListener("keydown", this.onModifier);
    window.removeEventListener("keyup", this.onModifier);
    window.removeEventListener("blur", this.onBlur);
    this.canvas.removeEventListener("pointerdown", this.onPointerDown);
    this.canvas.removeEventListener("pointermove", this.onPointerMove);
    this.canvas.removeEventListener("pointerup", this.onPointerUp);
    this.canvas.removeEventListener("pointercancel", this.onPointerUp);
    this.canvas.removeEventListener("pointerleave", this.onPointerLeave);
    this.canvas.removeEventListener("wheel", this.onWheel);
    this.canvas.removeEventListener("dblclick", this.onDoubleClick);
    this.canvas.removeEventListener("contextmenu", this.onContextMenu);
    if (this.hasGestures) {
      this.canvas.removeEventListener("gesturestart", this.onGestureStart);
      this.canvas.removeEventListener("gesturechange", this.onGestureChange);
      this.canvas.removeEventListener("gestureend", this.onGestureEnd);
    }
    this.canvas.remove();
    this.overlay.remove();
    this.lastFrame = null;
    this.needOlderCb = null;
    this.crosshairCb = null;
    this.marksHoverCb = null;
    this.noteClickCb = null;
    this.drawingCommitCb = null;
    this.drawingToolCb = null;
    this.drawingTextCb = null;
    this.drawingStyleCb = null;
    this.drawingMenuCb = null;
    this.drawingConfirmDeleteCb = null;
    this.drawingSelectionCb = null;
    this.replayActionCb = null;
    this.pickCb = null;
    this.alertClickCb = null;
    this.alertMenuCb = null;
    this.alertMoveCb = null;
    this.priceMenuCb = null;
    this.chartMenuCb = null;
  }

  // ---- Internals ----

  private grow(): void {
    const old = this.series;
    const s = emptySeries(old.time.length * 2 + 1024);
    for (const k of KEYS) s[k].set(old[k].subarray(0, old.count));
    s.count = old.count;
    this.series = s;
    this.rebuildShown(0);
  }

  /** Fills the shown series from bar `from` on (0 after a load, the last bar for a live update). */
  private rebuildShown(from: number): void {
    const s = this.series;
    const derive = this.type.derive;
    if (!derive) {
      this.shown = s;
      return;
    }
    if (this.shown === s || this.shown.time.length !== s.time.length) {
      this.shown = emptySeries(s.time.length);
      from = 0;
    }
    this.shown.count = s.count;
    derive.fill(s, this.shown, Math.max(0, Math.min(from, s.count - 1)));
  }

  /** Redraws both layers on the next frame. */
  private invalidate(): void {
    this.baseDirty = true;
    this.invalidateOverlay();
  }

  /** Redraws only the overlay on the next frame (unless the base is dirty too). */
  private invalidateOverlay(): void {
    this.overlayDirty = true;
    if (this.frame !== 0 || this.destroyed) return;
    this.frame = requestAnimationFrame(this.render);
  }

  private resize(): void {
    const rect = this.host.getBoundingClientRect();
    this.width = rect.width;
    this.height = rect.height;
    this.dpr = window.devicePixelRatio || 1;
    this.canvas.width = Math.max(1, Math.round(rect.width * this.dpr));
    this.canvas.height = Math.max(1, Math.round(rect.height * this.dpr));
    this.overlay.width = this.canvas.width;
    this.overlay.height = this.canvas.height;
    this.afterViewChange();
  }

  private plot() {
    return plotSize(this.width, this.height, this.axisWidth);
  }

  private clampView(): void {
    const { plotW } = this.plot();
    const n = this.series.count;
    if (n === 0 || plotW <= 0) return;
    const v = this.view;
    const lo = Math.min(n - 1, KEEP_VISIBLE_BARS);
    const hi = n - 1 + plotW / v.barWidth - KEEP_VISIBLE_BARS;
    if (v.rightIndex < lo) this.view = { barWidth: v.barWidth, rightIndex: lo };
    else if (v.rightIndex > hi) this.view = { barWidth: v.barWidth, rightIndex: hi };
  }

  /** Call after any change of data or viewport. */
  private afterViewChange(): void {
    this.clampView();
    this.updateCrosshair();
    this.checkNeedOlder();
    this.invalidate();
  }

  private checkNeedOlder(): void {
    if (!this.needOlderCb || this.atHistoryStart || this.olderPending || this.series.count === 0) return;
    const { plotW } = this.plot();
    if (plotW <= 0) return;
    if (xToIndex(this.view, 0, plotW) < NEED_OLDER_BARS) {
      this.olderPending = true;
      this.needOlderCb();
    }
  }

  private updateCrosshair(): void {
    const { plotW, plotH } = this.plot();
    const m = this.mouse;
    let index: number | null = null;
    if (m && m.x >= 0 && m.x < plotW && m.y >= 0 && m.y < plotH) {
      const i = Math.round(xToIndex(this.view, m.x, plotW));
      if (i >= 0 && i < this.series.count) index = i;
    }
    if (index !== this.crosshairIndex) {
      this.crosshairIndex = index;
      this.crosshairCb?.(index);
    }
  }

  /** Lays out the price plot and own panes for the current plot height. */
  private priceH(): number {
    const { plotH } = this.plot();
    const ind = this.ind;
    if (plotH !== this.layoutH) {
      this.layoutH = plotH;
      const layout = layoutPanes(plotH, ind.panes.length, this.volumeMode === "pane" ? VOLUME_HEIGHT : 0);
      ind.priceH = layout.priceH;
      ind.volume = layout.volume;
      ind.panes.forEach((p, i) => {
        p.top = layout.panes[i]!.top;
        p.height = layout.panes[i]!.height;
      });
    }
    return ind.priceH;
  }

  /** Chart index of value 0 of every layer; a binary search each, so it runs per frame. */
  private refreshOffsets(): void {
    const { layers, offsets } = this.ind;
    const s = this.series;
    for (let i = 0; i < layers.length; i++) {
      const c = layers[i]!.computed;
      offsets[i] = c ? alignOffset(s.time, s.count, c.firstTime) : null;
    }
  }

  private priceScale(priceH: number): PriceScale {
    this.refreshOffsets();
    if (!this.autoScale) return new PriceScale(this.manualRange[0], this.manualRange[1], priceH, this.mode);
    const { plotW } = this.plot();
    const s = this.series;
    const range = visibleRange(this.view, plotW, s.count);
    const ind = this.ind;
    let extra = ind.layers.length > 0 ? overlayRange(ind.layers, ind.offsets, range[0], range[1], ind.tickMul) : null;
    // The replay position's entry, stop and take stay in view: the stop and take are what the user drags.
    const levels = this.replay.scalePrices();
    if (levels.length > 0) {
      const lo = Math.min(...levels);
      const hi = Math.max(...levels);
      extra = extra ? [Math.min(extra[0], lo), Math.max(extra[1], hi)] : [lo, hi];
    }
    const b = this.type.extent === "close" ? { low: s.close, high: s.close } : this.shown;
    const [min, max] = autoscale(b.low, b.high, range, 0.08, this.mode, extra);
    return new PriceScale(min, max, priceH, this.mode);
  }

  /** Value scale and labels of every own pane over the visible bars. */
  private updatePanes(): void {
    const { plotW } = this.plot();
    const [first, last] = visibleRange(this.view, plotW, this.series.count);
    const ind = this.ind;
    for (const p of ind.panes) {
      const offset = ind.offsets[p.layer] ?? null;
      const range = offset === null || last < first ? null : paneRange(ind.layers[p.layer]!, offset, first, last);
      if (range && p.height > 0) {
        const [lo, hi] = autoscale(NO_BARS, NO_BARS, [0, -1], PANE_PADDING, "linear", range);
        p.scale = new PriceScale(lo, hi, p.height, "linear");
        p.ticks = p.scale.ticks(3);
      } else {
        p.scale = null;
        p.ticks = NO_TICKS;
      }
    }
  }

  private readonly render = (): void => {
    this.frame = 0;
    if (this.destroyed) return;
    if (window.devicePixelRatio !== this.dpr) {
      this.resize();
      return;
    }
    const started = performance.now();
    const debug = chartDebug();
    if (this.baseDirty) {
      this.baseDirty = false;
      this.renderBase();
      if (debug) {
        if (debug.baseMs.length >= 10_000) debug.baseMs.length = 0;
        debug.baseMs.push(performance.now() - started);
        debug.baseDraws++;
      }
    }
    if (this.overlayDirty) {
      this.overlayDirty = false;
      const overlayStarted = performance.now();
      this.renderOverlay();
      if (debug) {
        if (debug.overlayMs.length >= 10_000) debug.overlayMs.length = 0;
        debug.overlayMs.push(performance.now() - overlayStarted);
        debug.overlayDraws++;
      }
    }
    if (debug) {
      if (debug.drawMs.length >= 10_000) debug.drawMs.length = 0;
      debug.drawMs.push(performance.now() - started);
    }
  };

  private renderBase(): void {
    const priceH = this.priceH();
    const decimals = this.instrument?.priceScale ?? 0;
    const s = this.series;
    const lastClose = s.count > 0 ? s.close[s.count - 1]! : NaN;
    let scale = this.priceScale(priceH);
    this.updatePanes();
    const axis = priceAxisWidth(this.ctx, this.buffers, this.dpr, scale, decimals, lastClose, this.ind.panes);
    // Grow-only within one series, so the plot does not jitter as labels change length.
    if (axis.width > this.axisWidth) {
      this.axisWidth = axis.width;
      this.clampView();
      this.updateCrosshair();
      this.checkNeedOlder();
      scale = this.priceScale(priceH);
      this.updatePanes();
    }
    const { plotW } = this.plot();
    const historyStart =
      this.atHistoryStart && s.count > 0 && this.historyLabel ? this.historyLabel(s.time[0]!) : null;
    const f: FrameInput = {
      ctx: this.ctx,
      dpr: this.dpr,
      width: this.width,
      height: this.height,
      axisWidth: this.axisWidth,
      series: s,
      shown: this.shown,
      type: this.type,
      view: this.view,
      scale,
      priceDecimals: decimals,
      tf: this.tf,
      historyStart,
      theme: this.theme,
      indicators: this.ind,
      volume: this.volumeMode,
      qtyScale: this.instrument?.qtyScale ?? 0,
      countdown: this.countdownLeft() !== null,
    };
    this.countdownShown = f.countdown === true;
    draw(f, this.buffers);
    const coords = this.paintLayers(f, this.buffers, true);
    const dbgMarks = chartDebug();
    if (dbgMarks) {
      dbgMarks.agentAxisPrices = this.marks.axisPrices();
      dbgMarks.marksLegend = this.marks.legendBox();
      dbgMarks.priceHeight = coords.priceH;
    }
    this.lastFrame = f;
    // The marks under a still pointer may have changed with this frame (a step, a seek).
    const mm = this.mouse;
    const pw = this.plot();
    this.reportMarksHover(mm && mm.x >= 0 && mm.x < pw.plotW && mm.y >= 0 && mm.y < pw.plotH ? this.marks.hoverAt(mm.x, mm.y) : null);
    const debug = chartDebug();
    if (debug) {
      debug.axisWidth = this.axisWidth;
      debug.widestLabel = axis.widest;
      debug.widestText = axis.widestText;
      debug.canvasWidth = this.width;
      debug.plotWidth = plotW;
      debug.historyLabel = historyStart ? historyStart.join("|") : null;
      debug.panes = this.ind.panes.length;
      debug.volumePane = this.ind.volume ? { top: this.ind.volume.top, height: this.ind.volume.height } : null;
      debug.volumeMax = this.buffers.volumeMax;
      debug.lastBarTime = s.count > 0 ? s.time[s.count - 1]! : null;
      debug.indicatorLastTimes = this.ind.layers.flatMap((l) => (l.computed ? [l.computed.lastTime] : []));
      debug.autoScale = this.autoScale;
      debug.priceRange = [scale.min, scale.max];
      debug.chartType = this.type.id;
    }
  }

  /**
   * What the base layer draws over the bars after `draw`: alert levels (unless `alerts` is
   * false), drawings, agent marks, the replay, and their tags on the price axis.
   */
  private paintLayers(f: FrameInput, buf: RenderBuffers, alerts: boolean): Coords {
    const { ctx, dpr, theme, series: s } = f;
    const { plotW, plotH } = plotSize(f.width, f.height, f.axisWidth);
    const priceH = f.indicators ? f.indicators.priceH : plotH;
    // Months differ in length: 1M extrapolates by calendar months, not by 30 days.
    const step: Step = this.tf === "1M" ? "month" : (STEP_MS.get(this.tf) ?? 60 * MINUTE);
    // The magnet offers the real prices: on a line only the close, which is all it draws.
    const snap = this.type.snap === "close" ? closes(s) : s;
    const coords = new Coords(s.time, s.count, f.view, f.scale, plotW, priceH, step, f.priceDecimals, snap, this.extentOf());
    // Price tags are collected and laid out at the end, so they do not cover each other or the last price.
    const tags: PriceTag[] = [];
    const tag = (price: number, color: string) => tags.push({ price, color });
    // Under the drawings: a line the user drew at the same price stays on top.
    if (alerts) {
      this.alertLevels.paintBase(ctx, coords, dpr, theme, this.instrument);
      for (const p of this.alertLevels.axisPrices()) tag(p, theme.alert);
    }
    const timeTag = (x: number, t: number, color: string) => drawingTimeTag(ctx, f, buf, x, t, color);
    this.drawings.paintBase(ctx, coords, dpr, theme, tag, timeTag, alerts);
    this.marks.paintBase(ctx, coords, dpr, theme);
    // The replay's labels (cut tag, trade labels) are recorded, so the marks' labels keep clear of them.
    const taken: Box[] = [];
    recordPills(taken);
    try {
      this.replay.paintBase(ctx, coords, dpr, theme, this.marks.legendBox());
    } finally {
      recordPills(null);
    }
    this.marks.paintLabels(ctx, coords, dpr, theme, taken);
    const agentColor = theme.indicatorPalette[AGENT_SLOT] ?? theme.fg;
    for (const p of this.marks.axisPrices()) tag(p, agentColor);
    for (const { price, color } of this.replay.axisTags()) tag(price, color);
    drawPriceTags(ctx, f, buf, tags);
    return coords;
  }

  /**
   * A PNG of the chart as the base layer shows it, at max(2, devicePixelRatio) pixels per CSS px
   * (at most 16 Mpx): no crosshair, handles or "+", the last-price label without the countdown,
   * the legend drawn from `o`, and the brand strip under it when `o.brand` is given.
   */
  async snapshot(o: SnapshotOptions): Promise<Blob> {
    await Promise.all(SNAPSHOT_FONTS.map((font) => document.fonts.load(font)));
    const base = this.lastFrame;
    if (!base) throw new Error("the chart is not drawn yet");
    const strip = o.brand ? BRAND_HEIGHT : 0;
    const k = snapshotScale(base.width, base.height + strip, this.dpr);
    const canvas = document.createElement("canvas");
    canvas.width = Math.round(base.width * k);
    canvas.height = Math.round((base.height + strip) * k);
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error("no 2D canvas for the image");
    const debug = chartDebug();
    const texts: string[] = [];
    if (debug) {
      const fill = ctx.fillText.bind(ctx);
      ctx.fillText = (text: string, x: number, y: number) => {
        texts.push(text);
        fill(text, x, y);
      };
    }
    const f: FrameInput = { ...base, ctx, dpr: k, countdown: false };
    draw(f, new RenderBuffers());
    this.paintLayers(f, new RenderBuffers(), o.alerts);
    const ind = this.ind;
    const rows = ind.layers.map((l, i) => ({ instance: l.instance, paneTop: ind.panes.find((p) => p.layer === i)?.top ?? null }));
    paintLegend(ctx, k, o, rows, this.volumeMode === "pane" ? (ind.volume?.top ?? null) : null);
    if (o.brand) paintBrand(ctx, k, this.theme, base.width, base.height, o.brand.right);
    // The layers above keep what they hit-test against; the next frame draws them on screen again.
    this.invalidate();
    const blob = pngOf(canvas);
    if (debug) {
      debug.snapshotText = texts.join("\n");
      debug.snapshotSize = [canvas.width, canvas.height];
    }
    return blob;
  }

  private renderOverlay(): void {
    const f = this.lastFrame;
    if (!f) return;
    const { plotW, plotH } = this.plot();
    const m = this.mouse;
    const inPlot = m !== null && m.x >= 0 && m.x < plotW && m.y >= 0 && m.y < plotH;
    const ch = this.crosshair;
    if (inPlot) {
      // With ⌘ held and a tool picked, the crosshair sits on the bar price the ring shows.
      const snap = this.drawings.snapPreview();
      ch.x = snap ? snap.x : m.x;
      ch.y = snap ? snap.y : m.y;
      ch.index = this.crosshairIndex;
    }
    const dbg = chartDebug();
    if (dbg) dbg.crosshair = inPlot ? { x: ch.x, y: ch.y } : null;
    this.reportMarksHover(inPlot && m ? this.marks.hoverAt(m.x, m.y) : null);
    const octx = this.octx;
    let countdown: string | null = null;
    drawOverlay(f, octx, inPlot ? ch : null, this.buffers, () => {
      this.drawings.paintOverlay(
        octx,
        this.dpr,
        this.theme,
        (p, color) => drawingTag(octx, f, this.buffers, p, color),
        (x, t, color) => drawingTimeTag(octx, f, this.buffers, x, t, color),
      );
      if (this.pickCb && inPlot && this.crosshairIndex !== null) {
        const x = indexToX(this.view, this.crosshairIndex, plotW);
        this.replay.paintPick(octx, x, plotW, plotH, this.dpr, this.theme);
      }
      // Under the crosshair's price label, which covers it.
      const left = this.countdownShown ? this.countdownLeft() : null;
      if (this.countdown && left !== null && Number.isFinite(this.buffers.countdownY)) {
        countdown = this.countdown(left);
        drawCountdown(octx, f, this.buffers, countdown);
      }
    });
    if (dbg) dbg.countdown = countdown;
    // Over the crosshair line, at the left edge of its price label.
    const plus = m !== null && this.plusShown(m);
    if (plus) paintPlus(octx, plotW, m.y, this.dpr, this.onPlusAt(m), this.theme);
    const debug = chartDebug();
    if (debug) debug.plusButton = plus ? { x: plusX(plotW), y: m.y } : null;
  }

  /** The price in whole ticks at `y` on the price plot of the last frame, clamped to what a drawing or an alert can hold. */
  private priceAt(y: number): number | null {
    const f = this.lastFrame;
    if (!f) return null;
    const v = Math.round(f.scale.fromY(y));
    const price = Math.min(MAX_TICKS, Math.max(f.scale.mode === "log" ? 1 : -MAX_TICKS, v));
    return Number.isSafeInteger(price) ? price : null;
  }

  /** The "+" shows at the crosshair price: the mouse is on the price plot of a pair, nothing is dragged or picked. */
  private plusShown(p: { x: number; y: number }): boolean {
    return this.priceMenuCb !== null && this.instrument !== null && this.series.count > 0 && !this.drag && !this.pickCb && this.inPricePlot(p);
  }

  /** `p` is on the "+", which sits on the pointer's own row. */
  private onPlusAt(p: { x: number; y: number }): boolean {
    return this.plusShown(p) && onPlus(this.plot().plotW, this.priceH(), p.x, p.y, p.y);
  }

  private local(e: { clientX: number; clientY: number }): { x: number; y: number } {
    const r = this.canvas.getBoundingClientRect();
    return { x: e.clientX - r.left, y: e.clientY - r.top };
  }

  private readonly onPointerDown = (e: PointerEvent): void => {
    // On macOS Ctrl+click is a right click: `contextmenu` opens our menu instead.
    if (e.button !== 0 || macContextClick(e)) return;
    const p = this.local(e);
    const { plotW } = this.plot();
    const priceH = this.priceH();
    const onPriceAxis = p.x >= plotW && p.y < priceH;
    if (this.pickCb) {
      // Picking a replay start: the press pans like any other, and picks the bar on release
      // when it did not move (onPointerUp).
      this.mouse = p;
      this.updateCrosshair();
      this.drag = { kind: "pan", pointerId: e.pointerId, lastX: e.clientX, lastY: e.clientY, startY: e.clientY, pick: p };
      this.canvas.setPointerCapture(e.pointerId);
      return;
    }
    // The "+" opens its menu: no pan, no drawing, and focus stays where it was.
    if (this.onPlusAt(p)) {
      e.preventDefault();
      const price = this.priceAt(p.y);
      if (price !== null && this.instrument) this.priceMenuCb?.({ instrument: this.instrument, price, x: p.x, y: p.y });
      return;
    }
    // The replay's lines come first, then drawings: a tool places, a press on a drawing selects it.
    // A × acts at once (as the "+" does); a line starts a drag.
    const hit = this.inPricePlot(p) && this.replayActionCb ? this.replay.hitAt(p.x, p.y) : null;
    if (hit?.on === "x") {
      e.preventDefault();
      this.replayActionCb?.(this.replay.press(hit.line));
      return;
    }
    const level = hit !== null;
    if (hit) this.replay.startDrag(hit.line);
    const onDrawing =
      !level && this.inPricePlot(p) && this.drawings.pointerDown(p.x, p.y, e.shiftKey, cmdHeld(e));
    // An alert level selects its alert, and a drag moves it to another price.
    const alert = !level && !onDrawing ? this.alertLevels.hit(p.x, p.y) : null;
    if (alert) {
      this.alertClickCb?.(alert);
      if (this.alertMoveCb) this.alertLevels.startDrag(alert);
    }
    const kind = level ? "replay" : onDrawing ? "drawing" : alert && this.alertMoveCb ? "alert" : onPriceAxis ? "price" : "pan";
    this.drag = { kind, pointerId: e.pointerId, lastX: e.clientX, lastY: e.clientY, startY: e.clientY, from: p };
    this.canvas.setPointerCapture(e.pointerId);
    if (kind === "pan") this.canvas.style.cursor = "grabbing";
    else this.updateCursor(p);
  };

  private inPricePlot(p: { x: number; y: number }): boolean {
    return p.x >= 0 && p.x < this.plot().plotW && p.y >= 0 && p.y < this.priceH();
  }

  private updateCursor(p: { x: number; y: number }): void {
    if (this.pickCb) {
      this.canvas.style.cursor = "crosshair";
      return;
    }
    if (!this.drag && this.onPlusAt(p)) {
      this.canvas.style.cursor = "pointer";
      return;
    }
    const onPriceAxis = p.x >= this.plot().plotW && p.y < this.priceH();
    const hit = !this.drag && this.inPricePlot(p) && this.replayActionCb ? this.replay.hitAt(p.x, p.y) : null;
    if (hit?.on === "x") {
      this.canvas.style.cursor = "pointer";
      return;
    }
    const onLevel = this.replay.dragging || hit !== null;
    const onAlert = this.alertLevels.dragging || (!this.drag && this.alertLevels.hit(p.x, p.y) !== null);
    const alertCursor = this.alertMoveCb ? "ns-resize" : "pointer";
    this.canvas.style.cursor =
      onPriceAxis || onLevel ? "ns-resize" : (this.drawings.cursor() ?? (onAlert ? alertCursor : "crosshair"));
  }

  private readonly onPointerMove = (e: PointerEvent): void => {
    const p = this.local(e);
    this.mouse = p;
    const priceH = this.priceH();
    const d = this.drag;
    if (d?.kind === "replay" && d.pointerId === e.pointerId) {
      const price = this.priceAt(p.y);
      if (price !== null) this.replay.moveDrag(price);
      this.updateCrosshair();
      this.invalidate();
      return;
    }
    if (d?.kind === "alert" && d.pointerId === e.pointerId) {
      const price = this.priceAt(p.y);
      if (price !== null) this.alertLevels.moveDrag(price);
      this.updateCrosshair();
      this.invalidate();
      return;
    }
    if (d?.kind === "drawing" && d.pointerId === e.pointerId) {
      this.drawings.pointerMove(p.x, p.y, e.shiftKey, cmdHeld(e));
      this.updateCrosshair();
      this.invalidateOverlay();
      return;
    }
    if (d && d.pointerId === e.pointerId) {
      if (d.pick) {
        // Picking a replay start: a press that stays within the slop is a click, not a pan.
        if (Math.hypot(p.x - d.pick.x, p.y - d.pick.y) < PICK_SLOP) {
          this.updateCrosshair();
          this.invalidateOverlay();
          return;
        }
        d.pick = null;
        this.canvas.style.cursor = "grabbing";
      }
      const dx = e.clientX - d.lastX;
      const dy = e.clientY - d.lastY;
      d.lastX = e.clientX;
      d.lastY = e.clientY;
      if (d.kind === "pan") {
        if (!this.autoScale) this.shiftPrice(dy, priceH);
        else if (Math.abs(e.clientY - d.startY) >= PAN_FREEZE_SLOP && this.series.count > 0) {
          // A vertical pan under autoscale fixes the range on screen, then moves it by the whole
          // vertical distance of the press, so the price under the pointer follows it.
          this.freezeScale(priceH);
          this.shiftPrice(e.clientY - d.startY, priceH);
        }
        this.view = panBy(this.view, dx);
      } else {
        this.stretchPrice(dy, priceH);
      }
      this.afterViewChange();
      return;
    }
    // On the "+" no drawing is hovered and no placement is previewed.
    if (this.inPricePlot(p) && !this.onPlusAt(p)) this.drawings.pointerMove(p.x, p.y, e.shiftKey, cmdHeld(e));
    else this.drawings.leave();
    this.updateCursor(p);
    // Only the mouse moved: the base layer stays as it is.
    this.updateCrosshair();
    this.invalidateOverlay();
  };

  /** ⌘ (Ctrl) pressed or let go with the mouse still: drawings snap (and preview it) at once. */
  private readonly onModifier = (e: KeyboardEvent): void => {
    if (e.key !== "Meta" && e.key !== "Control") return;
    this.drawings.modifiers(cmdHeld(e));
  };

  /** The window lost focus: a ⌘ let go elsewhere never sends its keyup here. */
  private readonly onBlur = (): void => this.drawings.modifiers(false);

  private readonly onPointerUp = (e: PointerEvent): void => {
    if (this.drag?.pointerId !== e.pointerId) return;
    const { kind, pick, from } = this.drag;
    this.drag = null;
    if (this.canvas.hasPointerCapture(e.pointerId)) this.canvas.releasePointerCapture(e.pointerId);
    const p = this.local(e);
    if (pick && this.pickCb && e.type !== "pointercancel" && Math.hypot(p.x - pick.x, p.y - pick.y) < PICK_SLOP) {
      // A click (no drag) while picking a replay start: the bar under it is the start.
      this.mouse = p;
      this.updateCrosshair();
      const i = this.crosshairIndex;
      if (i !== null && p.y < this.plot().plotH) this.pickCb(this.series.time[i]!);
    }
    // A click (no drag) on a note marker: that note is picked (to show its moment); nothing selects.
    if (kind === "pan" && from && this.noteClickCb && e.type !== "pointercancel" && Math.hypot(p.x - from.x, p.y - from.y) < PICK_SLOP) {
      const h = this.marks.hoverAt(p.x, p.y);
      if (h?.kind === "notes") this.noteClickCb(h.notes.at(-1)!.time);
    }
    if (kind === "replay") {
      // A cancelled pointer leaves the lines as they were.
      const action = e.type === "pointercancel" ? (this.replay.endDrag(), null) : this.replay.endDrag();
      // A dropped level stays drawn there until the engine answers; refused, it goes back.
      if (action) void this.replayActionCb?.(action).then((taken) => this.replay.settle(taken) && this.invalidate());
      this.invalidate();
    }
    if (kind === "alert") {
      if (e.type === "pointercancel") this.alertLevels.cancelDrag();
      else {
        const moved = this.alertLevels.endDrag();
        const cb = this.alertMoveCb;
        if (moved && cb) {
          void cb(moved.id, moved.price)
            .catch(() => undefined)
            .then(() => this.alertLevels.settled());
        }
      }
      this.invalidate();
    }
    if (kind === "drawing") {
      // A cancelled pointer (a system gesture) stores nothing.
      if (e.type === "pointercancel") this.drawings.abort();
      else this.drawings.pointerUp(p.x, p.y, e.shiftKey, cmdHeld(e));
      this.invalidateOverlay();
    }
    this.updateCursor(p);
  };

  private readonly onPointerLeave = (): void => {
    if (this.drag) return;
    this.drawings.leave();
    this.mouse = null;
    this.updateCrosshair();
    this.invalidateOverlay();
  };

  private readonly onWheel = (e: WheelEvent): void => {
    e.preventDefault();
    // During a WebKit pinch the gesture events zoom; do not zoom twice.
    if (this.gestureActive && e.ctrlKey) return;
    const p = this.local(e);
    this.mouse = p;
    const { plotW } = this.plot();
    // Pixel deltas from a trackpad or wheel; line deltas from some mice.
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? this.height : 1;
    const dy = e.deltaY * unit;
    const dx = e.deltaX * unit;
    if (Math.abs(dx) > Math.abs(dy) && !e.ctrlKey) {
      // Horizontal two-finger scroll pans.
      this.view = panBy(this.view, -dx);
    } else {
      // Pinch arrives as a wheel event with ctrlKey and needs a stronger factor.
      const factor = Math.exp(-dy * (e.ctrlKey ? 0.01 : 0.002));
      const anchor = Math.min(Math.max(0, p.x), plotW);
      this.view = zoomAt(this.view, anchor, plotW, factor);
    }
    this.afterViewChange();
  };

  private readonly onGestureStart = (e: Event): void => {
    e.preventDefault();
    this.gestureActive = true;
    this.gestureScale = (e as GestureEventLike).scale || 1;
  };

  private readonly onGestureChange = (e: Event): void => {
    e.preventDefault();
    const g = e as GestureEventLike;
    const factor = gestureZoomFactor(this.gestureScale, g.scale);
    this.gestureScale = g.scale;
    if (factor === 1) return;
    const p = this.local(g);
    const { plotW } = this.plot();
    this.view = zoomAt(this.view, Math.min(Math.max(0, p.x), plotW), plotW, factor);
    this.afterViewChange();
  };

  private readonly onGestureEnd = (e: Event): void => {
    e.preventDefault();
    this.gestureActive = false;
    this.gestureScale = 1;
  };

  /**
   * Our own menu on a drawing, else on a price alert's level, else the chart's menu (on the
   * price axis, its scale menu); never the web view's (the window blocks it elsewhere, except in dev).
   */
  private readonly onContextMenu = (e: MouseEvent): void => {
    if (!import.meta.env.DEV) e.preventDefault();
    if (this.drag || this.pickCb) return;
    const p = this.local(e);
    const { plotW, plotH } = this.plot();
    if (p.x >= plotW && p.y >= 0 && p.y < this.priceH()) {
      e.preventDefault();
      this.chartMenuCb?.({ area: "axis", instrument: this.instrument, price: null, x: p.x, y: p.y });
      return;
    }
    if (!this.inPricePlot(p)) {
      if (p.x >= 0 && p.x < plotW && p.y >= 0 && p.y < plotH) {
        e.preventDefault();
        this.chartMenuCb?.({ area: "plot", instrument: this.instrument, price: null, x: p.x, y: p.y });
      }
      return;
    }
    if (this.drawings.contextMenu(p.x, p.y)) {
      e.preventDefault();
      return;
    }
    const alert = this.alertMenuCb ? this.alertLevels.hit(p.x, p.y) : null;
    if (alert) {
      e.preventDefault();
      this.alertMenuCb?.({ id: alert, x: p.x, y: p.y });
      return;
    }
    // The chart's menu starts with what the "+" offers at the price there (in a replay a buy or sell limit).
    e.preventDefault();
    const price = this.series.count > 0 ? this.priceAt(p.y) : null;
    this.chartMenuCb?.({ area: "plot", instrument: this.instrument, price, x: p.x, y: p.y });
  };

  private readonly onDoubleClick = (e: MouseEvent): void => {
    const p = this.local(e);
    if (this.inPricePlot(p)) {
      this.drawings.doubleClick(p.x, p.y);
      return;
    }
    if (p.x < this.plot().plotW || p.y >= this.priceH()) return;
    this.autoScale = true;
    this.invalidate();
  };

  private freezeScale(priceH: number): void {
    if (!this.autoScale) return;
    const s = this.priceScale(priceH);
    this.manualRange = [s.min, s.max];
    this.autoScale = false;
  }

  /** Drag on the price axis: down widens the range, up narrows it, around its centre. */
  private stretchPrice(dy: number, priceH: number): void {
    if (dy === 0 || priceH <= 0) return;
    this.freezeScale(priceH);
    const factor = Math.exp(dy * 0.005);
    const [lo, hi] = this.toScaleSpace(this.manualRange);
    const mid = (lo + hi) / 2;
    const half = Math.max(((hi - lo) / 2) * factor, 1e-9);
    this.manualRange = this.fromScaleSpace([mid - half, mid + half]);
  }

  /** Vertical drag on the plot moves the price range (autoscale is off by then). */
  private shiftPrice(dy: number, priceH: number): void {
    if (dy === 0 || priceH <= 0) return;
    const [lo, hi] = this.toScaleSpace(this.manualRange);
    const shift = (dy / priceH) * (hi - lo);
    this.manualRange = this.fromScaleSpace([lo + shift, hi + shift]);
  }

  private toScaleSpace([lo, hi]: [number, number]): [number, number] {
    return this.mode === "log" ? [Math.log(Math.max(1, lo)), Math.log(Math.max(1, hi))] : [lo, hi];
  }

  private fromScaleSpace([lo, hi]: [number, number]): [number, number] {
    return this.mode === "log" ? [Math.exp(lo), Math.exp(hi)] : [lo, hi];
  }
}

/**
 * The canvas as a PNG, encoded at once. Chromium's `toBlob` (WebView2) encodes in the page's idle
 * time and, with a frame pending, waited about 7 s; this blocks for tens of milliseconds instead.
 */
function pngOf(canvas: HTMLCanvasElement): Blob {
  const url = canvas.toDataURL("image/png");
  if (!url.startsWith("data:image/png;base64,")) throw new Error("the image could not be encoded");
  const text = atob(url.slice(url.indexOf(",") + 1));
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) bytes[i] = text.charCodeAt(i);
  return new Blob([bytes], { type: "image/png" });
}
