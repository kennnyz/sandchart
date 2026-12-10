import type { TimeframeCode } from "../backend/types";
import { formatCrosshairTime, formatPrice, formatTimeLabel } from "./format";
import {
  drawMarkers,
  drawPanes,
  drawPriceBands,
  drawPriceSeries,
  drawVolumeSeries,
  formatPaneValue,
  type IndicatorFrame,
  type PaneFrame,
} from "./renderIndicators";
import type { PriceScale } from "./scale";
import { MONO_FAMILY, PRICE_AXIS_WIDTH, SANS_FAMILY, TIME_AXIS_HEIGHT, type ChartTheme } from "./theme";
import { collectColumns, emptyColumns } from "./types/columns";
import type { ChartTypeDef } from "./types/registry";
import { drawVolume, formatVolume, overlayVolumeHeight, VOLUME_PANE_GAP, volumeAt, type VolumeMode } from "./volume";
import { indexToX, visibleRange, type Viewport } from "./viewport";

/** Columnar candles in typed arrays; only the first `count` entries are valid. */
export interface Series {
  time: Float64Array;
  open: Float64Array;
  high: Float64Array;
  low: Float64Array;
  close: Float64Array;
  volume: Float64Array;
  count: number;
}

/** Crosshair position in CSS px inside the plot; `index` is the bar it snaps to, if any. */
export interface Crosshair {
  x: number;
  y: number;
  index: number | null;
}

export interface FrameInput {
  ctx: CanvasRenderingContext2D;
  dpr: number;
  /** Whole canvas in CSS px. */
  width: number;
  height: number;
  /** Price axis width in CSS px (from `priceAxisWidth`). */
  axisWidth: number;
  /** The real candles: prices, the last-price line and the volume read them. */
  series: Series;
  /** What the chart type draws: `series` itself, or a series derived from it (Heikin Ashi). */
  shown: Series;
  type: ChartTypeDef;
  view: Viewport;
  /** Maps prices to CSS px rows of the price plot (the top `indicators.priceH` of the plot). */
  scale: PriceScale;
  priceDecimals: number;
  tf: TimeframeCode;
  /** Two lines for the start-of-history marker, or null when the first candle is not the first one. */
  historyStart: [string, string] | null;
  theme: ChartTheme;
  /** Indicator layers and own panes; null draws none and the price plot fills the plot. */
  indicators: IndicatorFrame | null;
  /** Where the volume goes; over the price when left out. The pane itself is `indicators.volume`. */
  volume?: VolumeMode;
  /** The instrument's quantity scale, for the volume pane's labels. */
  qtyScale?: number;
  /** The last-price label has a second line for the countdown, which the overlay writes. */
  countdown?: boolean;
}

const LABEL_HEIGHT = 18;
/** The last-price label with the countdown: the price line and a 14 px line under it (over it at the bottom). */
const COUNTDOWN_LABEL_HEIGHT = 32;
const LABEL_PAD = 8;
const MIN_TIME_LABEL_SPACING = 100;
const MIN_PRICE_TICK_SPACING = 56;
/** Half height of the background that covers a tick label under a crosshair label: the 11 px glyphs plus a margin. */
const COVER_HALF = 7;
/** Tint of the empty area left of the first candle (Design Reference, States). */
const HISTORY_TINT = "rgba(128,140,160,0.06)";

/** Scratch memory reused across frames so a frame allocates (almost) nothing. */
export class RenderBuffers {
  /** Pixel columns of the dense path (bars under 2 px), of the real and of the shown series. */
  readonly cols = emptyColumns();
  readonly shownCols = emptyColumns();
  markIndex = new Int32Array(512);
  markCount = 0;
  /** Price axis labels (price and own pane ticks) the last base frame drew: centre rows in CSS px. */
  priceLabelY = new Float64Array(128);
  priceLabelCount = 0;
  /** Time axis labels the last base frame drew: centre and half width in CSS px. */
  timeLabelX = new Float64Array(512);
  timeLabelHalf = new Float64Array(512);
  timeLabelCount = 0;
  /** Largest volume on screen in the last base frame's volume pane, 0 without one: its scale. */
  volumeMax = 0;
  /** Centre row (CSS px) of the countdown line of the last-price label in the last base frame; NaN without one. */
  countdownY = NaN;
  /** Top and bottom (CSS px) of the last-price label (with its countdown line) in the last base frame; NaN without one. */
  lastLabelTop = NaN;
  lastLabelBottom = NaN;
  /** The same as a pair, handed to the tag layout without allocating. */
  readonly lastLabelBlock = new Float64Array(2);
  /** Price tags queued for `drawPriceTags` in this frame, and their layout. */
  tagPrice = new Float64Array(16);
  readonly tagColor: string[] = [];
  tagCount = 0;
  readonly tagLayout = new TagLayout();
  private tagPicks = new Int32Array(16);

  /** Queues a price tag for `drawPriceTags`. */
  queueTag(price: number, color: string): void {
    if (this.tagCount === this.tagPrice.length) {
      const next = new Float64Array(this.tagPrice.length * 2);
      next.set(this.tagPrice);
      this.tagPrice = next;
    }
    this.tagPrice[this.tagCount] = price;
    this.tagColor[this.tagCount] = color;
    this.tagCount++;
  }

  /** Scratch for which queued tag each laid-out row draws. */
  tagPick(n: number): Int32Array {
    if (this.tagPicks.length < n) this.tagPicks = new Int32Array(Math.max(n, this.tagPicks.length * 2));
    return this.tagPicks;
  }
  private fontDpr = 0;
  font = "";
  private markerFontDpr = 0;
  private markerFontText = "";

  axisFont(dpr: number): string {
    if (dpr !== this.fontDpr) {
      this.fontDpr = dpr;
      this.font = `${11 * dpr}px ${MONO_FAMILY}`;
    }
    return this.font;
  }

  markerFont(dpr: number): string {
    if (dpr !== this.markerFontDpr) {
      this.markerFontDpr = dpr;
      this.markerFontText = `${10 * dpr}px ${MONO_FAMILY}`;
    }
    return this.markerFontText;
  }
}

export function plotSize(width: number, height: number, axisWidth: number): { plotW: number; plotH: number } {
  return { plotW: Math.max(0, width - axisWidth), plotH: Math.max(0, height - TIME_AXIS_HEIGHT) };
}

function priceTicks(scale: PriceScale): number[] {
  return scale.ticks(Math.max(2, Math.floor(scale.heightPx / MIN_PRICE_TICK_SPACING)));
}

/**
 * Widest price label (tick labels, last price, own pane labels, and the prices at the top
 * and bottom of the scale, which bound any crosshair price label) in CSS px, and the
 * price axis width that fits it: at least PRICE_AXIS_WIDTH, else the label plus padding.
 */
export function priceAxisWidth(
  ctx: CanvasRenderingContext2D,
  buf: RenderBuffers,
  dpr: number,
  scale: PriceScale,
  decimals: number,
  lastClose: number,
  panes: readonly PaneFrame[] = [],
): { width: number; widest: number; widestText: string } {
  ctx.font = buf.axisFont(dpr);
  let widest = 0;
  let widestText = "";
  const measure = (text: string) => {
    const w = ctx.measureText(text).width / dpr;
    if (w > widest) {
      widest = w;
      widestText = text;
    }
  };
  for (const t of priceTicks(scale)) measure(formatPrice(Math.round(t), decimals));
  if (Number.isFinite(lastClose)) measure(formatPrice(lastClose, decimals));
  if (scale.max > scale.min) {
    measure(formatPrice(Math.round(scale.fromY(0)), decimals));
    measure(formatPrice(Math.round(scale.fromY(scale.heightPx)), decimals));
  }
  for (const p of panes) for (const t of p.ticks) measure(formatPaneValue(t));
  return { width: Math.max(PRICE_AXIS_WIDTH, Math.ceil(widest + 2 * LABEL_PAD)), widest, widestText };
}

/**
 * Base layer: everything except the crosshair. Records where it drew the axis labels,
 * so the overlay can cover the ones under its crosshair labels.
 */
export function draw(f: FrameInput, buf: RenderBuffers): void {
  const { ctx, dpr, theme: th, series: s, view } = f;
  const { plotW, plotH } = plotSize(f.width, f.height, f.axisWidth);
  const W = Math.round(f.width * dpr);
  const H = Math.round(f.height * dpr);
  const pw = Math.round(plotW * dpr);
  const ph = Math.round(plotH * dpr);
  const px = Math.max(1, Math.round(dpr));
  const ind = f.indicators;
  // Price plot on top; own panes (if any) fill the rest of the plot height.
  const priceH = ind ? ind.priceH : plotH;
  const pph = Math.round(priceH * dpr);

  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.globalAlpha = 1;
  ctx.setLineDash([]);
  ctx.fillStyle = th.bg;
  ctx.fillRect(0, 0, W, H);
  buf.priceLabelCount = 0;
  buf.timeLabelCount = 0;
  buf.volumeMax = 0;
  buf.countdownY = NaN;
  buf.lastLabelTop = NaN;
  buf.lastLabelBottom = NaN;
  if (plotW <= 0 || plotH <= 0) return;

  const [first, last] = visibleRange(view, plotW, s.count);
  const hasBars = last >= first && s.count > 0;
  const ticks = priceTicks(f.scale);
  if (hasBars) timeMarks(f, buf, first, last, plotW);

  // Grid.
  ctx.fillStyle = th.grid;
  for (const t of ticks) {
    const y = Math.round(f.scale.toY(t) * dpr);
    if (y >= 0 && y < pph) ctx.fillRect(0, y, pw, px);
  }
  for (let m = 0; m < buf.markCount; m++) {
    const x = Math.round(indexToX(view, buf.markIndex[m]!, plotW) * dpr);
    ctx.fillRect(x, 0, px, ph);
  }

  ctx.save();
  ctx.beginPath();
  ctx.rect(0, 0, pw, pph);
  ctx.clip();
  if (f.historyStart && s.count > 0) drawHistoryStart(f, plotW, priceH, px);
  const layers = hasBars && ind !== null && ind.layers.length > 0;
  // Order: bands under the candles; lines, histograms and markers over them.
  if (layers) drawPriceBands(f, ind, first, last, plotW);
  const cols = hasBars && view.barWidth < 2 ? collectColumns(s, first, last, view, plotW, buf.cols) : null;
  const mode = f.volume ?? "overlay";
  const volumePane = mode === "pane" ? (ind?.volume ?? null) : null;
  if (hasBars) {
    if (mode === "overlay") {
      const vh = overlayVolumeHeight(priceH);
      const vMax = drawVolume(f, s, cols, priceH, vh, plotW, first, last, px);
      if (layers) drawVolumeSeries(f, ind, first, last, plotW, priceH, vh, vMax);
    }
    if (!cols) f.type.paint(f, plotW, priceH, first, last, px);
    else f.type.paintDense(f, f.shown === s ? cols : collectColumns(f.shown, first, last, view, plotW, buf.shownCols), priceH, px);
  }
  if (layers) {
    drawPriceSeries(f, ind, first, last, plotW);
    drawMarkers(f, ind, buf, first, last, plotW);
  }

  const lastClose = s.count > 0 ? s.close[s.count - 1]! : NaN;
  const lastY = s.count > 0 ? f.scale.toY(lastClose) : NaN;
  const label = lastLabelBox(lastY, priceH, f.countdown === true);
  ctx.lineWidth = px;
  if (Number.isFinite(lastY)) {
    ctx.strokeStyle = th.lastPriceLine;
    ctx.setLineDash([2 * px, 2 * px]);
    const y = Math.round(lastY * dpr) + px / 2;
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(pw, y);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  ctx.restore();

  if (volumePane) {
    ctx.fillStyle = th.line;
    ctx.fillRect(0, Math.round(volumePane.top * dpr), W, px);
    if (hasBars && volumePane.height > VOLUME_PANE_GAP) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(0, Math.round(volumePane.top * dpr) + px, pw, Math.round(volumePane.height * dpr) - px);
      ctx.clip();
      const bottom = volumePane.top + volumePane.height;
      const vh = volumePane.height - VOLUME_PANE_GAP;
      buf.volumeMax = drawVolume(f, s, cols, bottom, vh, plotW, first, last, px);
      if (layers) drawVolumeSeries(f, ind, first, last, plotW, bottom, vh, buf.volumeMax);
      ctx.restore();
    }
  }

  if (ind && ind.panes.length > 0) {
    if (layers) drawPanes(f, ind, first, last, plotW, pw, W, px);
    // Separators only: no bars yet, but the panes keep their place.
    else for (const p of ind.panes) {
      ctx.fillStyle = th.line;
      ctx.fillRect(0, Math.round(p.top * dpr), W, px);
    }
  }

  // Axis borders.
  ctx.fillStyle = th.line;
  ctx.fillRect(pw, 0, px, H);
  ctx.fillRect(0, ph, W, px);

  ctx.font = buf.axisFont(dpr);
  ctx.textBaseline = "middle";

  // Price axis: tick labels hidden where the last-price label sits.
  ctx.fillStyle = th.muted;
  ctx.textAlign = "left";
  let prevLabel = NaN;
  for (const t of ticks) {
    const ticksValue = Math.round(t);
    if (ticksValue === prevLabel) continue;
    prevLabel = ticksValue;
    const y = f.scale.toY(t);
    if (y < LABEL_HEIGHT / 2 || y > priceH - LABEL_HEIGHT / 2) continue;
    if (y > label.top - LABEL_HEIGHT / 2 && y < label.top + label.height + LABEL_HEIGHT / 2) continue;
    const row = Math.round(y * dpr);
    ctx.fillText(formatPrice(ticksValue, f.priceDecimals), pw + LABEL_PAD * dpr, row);
    recordPriceLabel(buf, row / dpr);
  }

  // Own pane labels: hidden at the pane edges.
  if (ind) {
    for (const p of ind.panes) {
      if (!p.scale) continue;
      for (const t of p.ticks) {
        const y = p.top + p.scale.toY(t);
        if (y < p.top + LABEL_HEIGHT / 2 || y > p.top + p.height - LABEL_HEIGHT / 2) continue;
        const row = Math.round(y * dpr);
        ctx.fillText(formatPaneValue(t), pw + LABEL_PAD * dpr, row);
        recordPriceLabel(buf, row / dpr);
      }
    }
  }

  // Volume pane scale: the largest volume on screen and its half.
  if (volumePane && buf.volumeMax > 0) {
    for (const k of [1, 0.5]) {
      const y = volumePane.top + VOLUME_PANE_GAP + (1 - k) * (volumePane.height - VOLUME_PANE_GAP);
      if (y < volumePane.top + LABEL_HEIGHT / 2 || y > volumePane.top + volumePane.height - LABEL_HEIGHT / 2) continue;
      const row = Math.round(y * dpr);
      ctx.fillText(formatVolume(buf.volumeMax * k, f.qtyScale ?? 0), pw + LABEL_PAD * dpr, row);
      recordPriceLabel(buf, row / dpr);
    }
  }

  ctx.textAlign = "center";
  const timeY = ph + Math.round((TIME_AXIS_HEIGHT / 2) * dpr);
  for (let m = 0; m < buf.markCount; m++) {
    const i = buf.markIndex[m]!;
    const prev = i > 0 ? s.time[i - 1]! : null;
    const text = formatTimeLabel(s.time[i]!, f.tf, prev);
    const x = Math.round(indexToX(view, i, plotW) * dpr);
    ctx.fillText(text, x, timeY);
    if (buf.timeLabelCount < buf.timeLabelX.length) {
      buf.timeLabelX[buf.timeLabelCount] = x / dpr;
      buf.timeLabelHalf[buf.timeLabelCount] = ctx.measureText(text).width / 2 / dpr;
      buf.timeLabelCount++;
    }
  }

  if (Number.isFinite(lastY) && lastY >= 0 && lastY <= priceH) {
    if (f.countdown) {
      ctx.fillStyle = th.lastPriceBg;
      ctx.fillRect(pw, Math.round(label.top * dpr), W - pw, Math.round(label.height * dpr));
      buf.countdownY = label.second;
    }
    buf.lastLabelTop = label.top;
    buf.lastLabelBottom = label.top + label.height;
    priceLabel(ctx, formatPrice(lastClose, f.priceDecimals), lastY, pw, W, dpr, th.lastPriceBg, th.lastPriceText);
  }
}

/** Where the last-price label at row `y` sits: one line, or with the countdown a second line under the price (over it near the bottom). */
function lastLabelBox(y: number, priceH: number, countdown: boolean): { top: number; height: number; second: number } {
  const half = LABEL_HEIGHT / 2;
  if (!countdown) return { top: y - half, height: LABEL_HEIGHT, second: NaN };
  const extra = COUNTDOWN_LABEL_HEIGHT - LABEL_HEIGHT;
  return y + half + extra <= priceH
    ? { top: y - half, height: COUNTDOWN_LABEL_HEIGHT, second: y + half + extra / 2 }
    : { top: y + half - COUNTDOWN_LABEL_HEIGHT, height: COUNTDOWN_LABEL_HEIGHT, second: y - half - extra / 2 };
}

/**
 * The countdown line of the last-price label, on the overlay with its own ground (tags of the
 * base layer may lie over the label); nothing when the last base frame drew no such line.
 */
export function drawCountdown(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, text: string): void {
  const y = buf.countdownY;
  if (!Number.isFinite(y)) return;
  const { dpr, theme: th } = f;
  const { plotW } = plotSize(f.width, f.height, f.axisWidth);
  const pw = Math.round(plotW * dpr);
  const W = Math.round(f.width * dpr);
  const h = Math.round((COUNTDOWN_LABEL_HEIGHT - LABEL_HEIGHT) * dpr);
  const top = Math.round(y * dpr - h / 2);
  ctx.fillStyle = th.lastPriceBg;
  ctx.fillRect(pw, top, W - pw, h);
  ctx.font = buf.markerFont(dpr);
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillStyle = th.lastPriceText;
  ctx.fillText(text, pw + LABEL_PAD * dpr, top + h / 2);
}

function recordPriceLabel(buf: RenderBuffers, y: number): void {
  if (buf.priceLabelCount < buf.priceLabelY.length) buf.priceLabelY[buf.priceLabelCount++] = y;
}

/**
 * Overlay layer, on a transparent canvas of the same size above the base: the crosshair
 * lines over the price plot and every own pane, and its labels on both axes. `f` and
 * `buf` are those of the last base frame. Axis labels the crosshair labels would crowd
 * are covered with the chart ground instead of being left out of the base frame.
 * `under` draws first, right after the clear.
 */
export function drawOverlay(
  f: FrameInput,
  ctx: CanvasRenderingContext2D,
  ch: Crosshair | null,
  buf: RenderBuffers,
  under?: () => void,
): void {
  const { dpr, theme: th, series: s, view } = f;
  const { plotW, plotH } = plotSize(f.width, f.height, f.axisWidth);
  const W = Math.round(f.width * dpr);
  const H = Math.round(f.height * dpr);
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, W, H);
  // What sits under the crosshair (drawing handles and previews); it leaves the transform as it was.
  under?.();
  if (!ch || plotW <= 0 || plotH <= 0) return;
  const pw = Math.round(plotW * dpr);
  const ph = Math.round(plotH * dpr);
  const px = Math.max(1, Math.round(dpr));
  const ind = f.indicators;
  const priceH = ind ? ind.priceH : plotH;

  // The vertical line crosses the price plot and every own pane.
  const chX = ch.index === null ? ch.x : indexToX(view, ch.index, plotW);
  ctx.save();
  ctx.beginPath();
  ctx.rect(0, 0, pw, ph);
  ctx.clip();
  ctx.globalAlpha = 1;
  // One device pixel: what the crosshair has always been drawn with (the base frame's
  // `lineWidth = px` never reached it, it was set inside a save/restore).
  ctx.lineWidth = 1;
  ctx.strokeStyle = th.muted;
  ctx.setLineDash([4 * px, 4 * px]);
  ctx.beginPath();
  const x = Math.round(chX * dpr) + px / 2;
  const y = Math.round(ch.y * dpr) + px / 2;
  ctx.moveTo(x, 0);
  ctx.lineTo(x, ph);
  ctx.moveTo(0, y);
  ctx.lineTo(pw, y);
  ctx.stroke();
  ctx.setLineDash([]);
  ctx.restore();

  // Price axis: cover the tick labels next to the crosshair label, then draw it.
  ctx.fillStyle = th.bg;
  const coverH = 2 * COVER_HALF * dpr;
  for (let k = 0; k < buf.priceLabelCount; k++) {
    const ly = buf.priceLabelY[k]!;
    if (Math.abs(ly - ch.y) < LABEL_HEIGHT) ctx.fillRect(pw + px, Math.round(ly * dpr - coverH / 2), W - pw - px, coverH);
  }
  ctx.font = buf.axisFont(dpr);
  ctx.textBaseline = "middle";
  const vp = f.volume === "pane" ? (ind?.volume ?? null) : null;
  if (ch.y < priceH) {
    const price = Math.round(f.scale.fromY(ch.y));
    priceLabel(ctx, formatPrice(price, f.priceDecimals), ch.y, pw, W, dpr, th.crosshairLabelBg, th.fg);
  } else if (vp && ch.y < vp.top + vp.height) {
    if (buf.volumeMax > 0) {
      const v = volumeAt(vp, buf.volumeMax, ch.y);
      priceLabel(ctx, formatVolume(v, f.qtyScale ?? 0), ch.y, pw, W, dpr, th.crosshairLabelBg, th.fg);
    }
  } else if (ind) {
    for (const p of ind.panes) {
      if (ch.y < p.top || ch.y >= p.top + p.height) continue;
      if (p.scale) priceLabel(ctx, formatPaneValue(p.scale.fromY(ch.y - p.top)), ch.y, pw, W, dpr, th.crosshairLabelBg, th.fg);
      break;
    }
  }

  // Time axis: the same for the labels next to the crosshair time label.
  if (ch.index === null) return;
  const chTime = formatCrosshairTime(s.time[ch.index]!, f.tf, true);
  const chHalf = ctx.measureText(chTime).width / 2 / dpr + LABEL_PAD;
  ctx.fillStyle = th.bg;
  for (let k = 0; k < buf.timeLabelCount; k++) {
    const lx = buf.timeLabelX[k]!;
    const half = buf.timeLabelHalf[k]!;
    if (Math.abs(lx - chX) >= chHalf + half + LABEL_PAD) continue;
    const left = Math.floor((lx - half) * dpr) - px;
    ctx.fillRect(left, ph + px, Math.ceil((lx + half) * dpr) + px - left, H - ph - px);
  }
  timeLabel(ctx, chTime, chX, ph, pw, dpr, th.crosshairLabelBg, th.fg);
}

/**
 * A drawing's price tag on the price axis, `bg` with the chart ground as text, on either
 * layer: the tick labels it would crowd are covered first. Nothing outside the price plot.
 */
export function drawingTag(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, price: number, bg: string): void {
  const { plotH } = plotSize(f.width, f.height, f.axisWidth);
  const priceH = f.indicators ? f.indicators.priceH : plotH;
  const y = f.scale.toY(price);
  if (y >= 0 && y <= priceH) tagAt(ctx, f, buf, y, price, bg);
}

/**
 * The base layer's price tags, laid out so none covers another or the last-price label
 * (with its countdown): a tag that would overlap is moved up or down as little as it can,
 * the way TradingView stacks its axis labels. Tags of the same price and colour are drawn
 * once; tags that do not fit on the price axis at all are left out. Takes the tags queued
 * with `buf.queueTag` and empties the queue.
 */
export function drawPriceTags(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers): void {
  const { plotH } = plotSize(f.width, f.height, f.axisWidth);
  const priceH = f.indicators ? f.indicators.priceH : plotH;
  const lay = buf.tagLayout;
  const queued = buf.tagCount;
  buf.tagCount = 0;
  lay.reset();
  // Which queued tag each laid-out row draws.
  const pick = buf.tagPick(queued);
  for (let i = 0; i < queued; i++) {
    const price = buf.tagPrice[i]!;
    const color = buf.tagColor[i]!;
    let dup = false;
    for (let j = 0; j < i && !dup; j++) dup = buf.tagPrice[j] === price && buf.tagColor[j] === color;
    if (dup) continue;
    const y = f.scale.toY(price);
    if (y >= 0 && y <= priceH) pick[lay.push(y)] = i;
  }
  const block = Number.isFinite(buf.lastLabelTop) ? buf.lastLabelBlock : null;
  if (block) {
    block[0] = buf.lastLabelTop;
    block[1] = buf.lastLabelBottom;
  }
  // One pixel between stacked tags, so tags of one colour do not merge into a slab.
  lay.layout(LABEL_HEIGHT + 1, priceH, block);
  // Cover the tick labels under every row first: a tag drawn later must not wipe one drawn before.
  for (let k = 0; k < lay.count; k++) if (Number.isFinite(lay.out[k]!)) coverTicks(ctx, f, buf, lay.out[k]!);
  for (let k = 0; k < lay.count; k++) {
    const y = lay.out[k]!;
    if (Number.isFinite(y)) tagLabel(ctx, f, buf, y, buf.tagPrice[pick[k]!]!, buf.tagColor[pick[k]!]!);
  }
}

/**
 * Rows for labels of height `h` on a strip `[0, height]`: `push` the rows they want, then
 * `layout` puts in `out` (index for index) rows where no two overlap, none leaves the strip
 * and none overlaps `block` (a fixed label's top and bottom). A label wanted above the block's
 * middle goes above it, one below goes below; when a side is full its labels nearest the block
 * go to the other side, and labels that fit nowhere get NaN. Each run of crowded labels is
 * centred on where its labels want to be. Reused across frames: it allocates only to grow.
 */
export class TagLayout {
  count = 0;
  want = new Float64Array(16);
  out = new Float64Array(16);
  private order = new Int32Array(16);
  private runFirst = new Float64Array(16);
  private runN = new Int32Array(16);
  private runSum = new Float64Array(16);

  reset(): void {
    this.count = 0;
  }

  /** Adds a label wanted at row `y`; returns its index. */
  push(y: number): number {
    if (this.count === this.want.length) this.grow();
    this.want[this.count] = y;
    return this.count++;
  }

  layout(h: number, height: number, block: ArrayLike<number> | null): void {
    const n = this.count;
    const { want, order, out } = this;
    // Sort by wanted row (insertion sort: a handful of labels, stable).
    for (let i = 0; i < n; i++) {
      let j = i;
      while (j > 0 && want[order[j - 1]!]! > want[i]!) {
        order[j] = order[j - 1]!;
        j--;
      }
      order[j] = i;
    }
    const lo = h / 2;
    const hi = height - h / 2;
    const upHi = block ? block[0]! - h / 2 : hi;
    const downLo = block ? block[1]! + h / 2 : lo;
    const upRoom = rowsBetween(lo, upHi, h);
    const downRoom = block ? rowsBetween(downLo, hi, h) : 0;
    const mid = block ? (block[0]! + block[1]!) / 2 : Infinity;
    // How many go above (the first `k` in order); the rest go below.
    let k = 0;
    while (k < n && want[order[k]!]! < mid) k++;
    if (k > upRoom) k = Math.max(upRoom, n - downRoom);
    if (n - k > downRoom) k = Math.min(upRoom, n - downRoom);
    k = Math.max(0, Math.min(k, n));
    for (let i = 0; i < n; i++) out[i] = NaN;
    // Too many for a side: the ones farthest from the block are left out.
    const up = Math.min(k, upRoom);
    this.place(k - up, k, lo, upHi, h);
    this.place(k, k + Math.min(n - k, downRoom), downLo, hi, h);
  }

  /** Lays out `order[from..to)` (sorted by wanted row) between centres `lo` and `hi`; they fit. */
  private place(from: number, to: number, lo: number, hi: number, h: number): void {
    const { want, order, out, runFirst, runN, runSum } = this;
    let runs = 0;
    for (let i = from; i < to; i++) {
      runFirst[runs] = 0;
      runN[runs] = 1;
      runSum[runs] = want[order[i]!]!;
      runs++;
      for (;;) {
        const r = runs - 1;
        const m = runN[r]!;
        runFirst[r] = Math.max(lo, Math.min(runSum[r]! / m - ((m - 1) * h) / 2, hi - (m - 1) * h));
        // Merge with the run above while they overlap.
        if (r === 0 || runFirst[r - 1]! + runN[r - 1]! * h <= runFirst[r]!) break;
        runN[r - 1] = runN[r - 1]! + m;
        runSum[r - 1] = runSum[r - 1]! + runSum[r]!;
        runs--;
      }
    }
    let i = from;
    for (let r = 0; r < runs; r++) for (let j = 0; j < runN[r]!; j++) out[order[i++]!] = runFirst[r]! + j * h;
  }

  private grow(): void {
    const size = this.want.length * 2;
    const f64 = (a: Float64Array) => {
      const b = new Float64Array(size);
      b.set(a);
      return b;
    };
    this.want = f64(this.want);
    this.out = new Float64Array(size);
    this.order = new Int32Array(size);
    this.runFirst = new Float64Array(size);
    this.runN = new Int32Array(size);
    this.runSum = new Float64Array(size);
  }
}

/** How many labels of height `h` fit with centres from `a` to `b`. */
function rowsBetween(a: number, b: number, h: number): number {
  return b >= a ? Math.floor((b - a) / h + 1e-9) + 1 : 0;
}

/** One price tag drawn at row `y` (CSS px), covering the tick labels it would crowd. */
function tagAt(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, y: number, price: number, bg: string): void {
  coverTicks(ctx, f, buf, y);
  tagLabel(ctx, f, buf, y, price, bg);
}

/** Covers with the chart ground the tick labels a tag at row `y` would crowd. */
function coverTicks(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, y: number): void {
  const { dpr, theme: th } = f;
  const { plotW } = plotSize(f.width, f.height, f.axisWidth);
  if (plotW <= 0) return;
  const pw = Math.round(plotW * dpr);
  const W = Math.round(f.width * dpr);
  const px = Math.max(1, Math.round(dpr));
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = th.bg;
  const coverH = 2 * COVER_HALF * dpr;
  for (let k = 0; k < buf.priceLabelCount; k++) {
    const ly = buf.priceLabelY[k]!;
    if (Math.abs(ly - y) < LABEL_HEIGHT) ctx.fillRect(pw + px, Math.round(ly * dpr - coverH / 2), W - pw - px, coverH);
  }
}

/** The label of a tag at row `y`, `bg` with the chart ground as text. */
function tagLabel(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, y: number, price: number, bg: string): void {
  const { dpr, theme: th } = f;
  const { plotW } = plotSize(f.width, f.height, f.axisWidth);
  if (plotW <= 0) return;
  const pw = Math.round(plotW * dpr);
  const W = Math.round(f.width * dpr);
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.font = buf.axisFont(dpr);
  ctx.textBaseline = "middle";
  priceLabel(ctx, formatPrice(price, f.priceDecimals), y, pw, W, dpr, bg, th.bg);
}

/**
 * A drawing's time tag on the time axis at `xCss` (a vertical line's), `bg` with the chart ground
 * as text: the time labels it would crowd are covered first. Nothing outside the plot's width.
 */
export function drawingTimeTag(ctx: CanvasRenderingContext2D, f: FrameInput, buf: RenderBuffers, xCss: number, time: number, bg: string): void {
  const { dpr, theme: th } = f;
  const { plotW, plotH } = plotSize(f.width, f.height, f.axisWidth);
  if (!(xCss >= 0 && xCss <= plotW) || plotH <= 0) return;
  const pw = Math.round(plotW * dpr);
  const ph = Math.round(plotH * dpr);
  const H = Math.round(f.height * dpr);
  const px = Math.max(1, Math.round(dpr));
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.font = buf.axisFont(dpr);
  ctx.textBaseline = "middle";
  const text = formatCrosshairTime(time, f.tf, true);
  const half = ctx.measureText(text).width / 2 / dpr + LABEL_PAD;
  ctx.fillStyle = th.bg;
  for (let k = 0; k < buf.timeLabelCount; k++) {
    const lx = buf.timeLabelX[k]!;
    const lh = buf.timeLabelHalf[k]!;
    if (Math.abs(lx - xCss) >= half + lh + LABEL_PAD) continue;
    const left = Math.floor((lx - lh) * dpr) - px;
    ctx.fillRect(left, ph + px, Math.ceil((lx + lh) * dpr) + px - left, H - ph - px);
  }
  timeLabel(ctx, text, xCss, ph, pw, dpr, bg, th.bg);
}

/** Tints the area before the first candle, draws a 1 px line at its edge and the label. */
function drawHistoryStart(f: FrameInput, plotW: number, plotH: number, px: number): void {
  const { ctx, dpr, theme: th, view } = f;
  const edge = indexToX(view, 0, plotW) - view.barWidth / 2;
  if (edge <= 0 || edge >= plotW) return;
  const x = Math.round(edge * dpr);
  ctx.fillStyle = HISTORY_TINT;
  ctx.fillRect(0, 0, x, Math.round(plotH * dpr));
  ctx.fillStyle = th.muted;
  ctx.fillRect(x, 0, px, Math.round(plotH * dpr));

  const [title, detail] = f.historyStart!;
  const gap = 10 * dpr;
  const y = Math.round((plotH / 2) * dpr);
  ctx.textBaseline = "middle";
  // Left of the line when there is room for it, otherwise right of it.
  ctx.font = `600 ${12 * dpr}px ${SANS_FAMILY}`;
  const room = x - gap > Math.max(ctx.measureText(title).width, ctx.measureText(detail).width + 20 * dpr);
  ctx.textAlign = room ? "right" : "left";
  const tx = room ? x - gap : x + gap;
  ctx.fillStyle = th.fg;
  ctx.fillText(title, tx, y - 9 * dpr);
  ctx.font = `${11 * dpr}px ${MONO_FAMILY}`;
  ctx.fillStyle = th.muted;
  ctx.fillText(detail, tx, y + 9 * dpr);
}

function priceLabel(
  ctx: CanvasRenderingContext2D,
  text: string,
  yCss: number,
  pw: number,
  W: number,
  dpr: number,
  bg: string,
  fg: string,
): void {
  const h = Math.round(LABEL_HEIGHT * dpr);
  const top = Math.round(yCss * dpr - h / 2);
  ctx.fillStyle = bg;
  ctx.fillRect(pw, top, W - pw, h);
  ctx.fillStyle = fg;
  ctx.textAlign = "left";
  ctx.fillText(text, pw + LABEL_PAD * dpr, top + h / 2);
}

function timeLabel(
  ctx: CanvasRenderingContext2D,
  text: string,
  xCss: number,
  ph: number,
  pw: number,
  dpr: number,
  bg: string,
  fg: string,
): void {
  const w = ctx.measureText(text).width + 2 * LABEL_PAD * dpr;
  const h = Math.round((TIME_AXIS_HEIGHT - 4) * dpr);
  const left = Math.round(Math.min(Math.max(0, xCss * dpr - w / 2), pw - w));
  const top = ph + Math.round(2 * dpr);
  ctx.fillStyle = bg;
  ctx.fillRect(left, top, Math.round(w), h);
  ctx.fillStyle = fg;
  ctx.textAlign = "center";
  ctx.fillText(text, left + w / 2, top + h / 2);
}

// ---- Time axis marks ----

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;
const MS_INTERVALS = [
  MINUTE, 2 * MINUTE, 5 * MINUTE, 10 * MINUTE, 15 * MINUTE, 30 * MINUTE,
  HOUR, 2 * HOUR, 3 * HOUR, 4 * HOUR, 6 * HOUR, 12 * HOUR,
  DAY, 2 * DAY, 7 * DAY, 14 * DAY,
];
const MONTH_STEPS = [1, 2, 3, 6];
const YEAR_STEPS = [1, 2, 5, 10, 20, 50, 100];
const AVG_MONTH = 30.44 * DAY;

/** Months since year 0 for a UTC time, without allocating a Date (civil-from-days). */
function monthNumber(ms: number): number {
  const z = Math.floor(ms / DAY) + 719_468;
  const era = Math.floor(z / 146_097);
  const doe = z - era * 146_097;
  const yoe = Math.floor((doe - Math.floor(doe / 1460) + Math.floor(doe / 36_524) - Math.floor(doe / 146_096)) / 365);
  const doy = doe - (365 * yoe + Math.floor(yoe / 4) - Math.floor(yoe / 100));
  const mp = Math.floor((5 * doy + 2) / 153);
  const m = mp < 10 ? mp + 3 : mp - 9;
  const y = yoe + era * 400 + (m <= 2 ? 1 : 0);
  return y * 12 + (m - 1);
}

/** Marks bars that start a new round interval, roughly MIN_TIME_LABEL_SPACING px apart. */
function timeMarks(f: FrameInput, buf: RenderBuffers, first: number, last: number, plotW: number): void {
  const s = f.series;
  buf.markCount = 0;
  const step = s.count > 1 ? s.time[s.count - 1]! - s.time[s.count - 2]! : HOUR;
  const minMs = (MIN_TIME_LABEL_SPACING / f.view.barWidth) * step;
  let kind = 0; // 0: fixed ms, 1: months, 2: years
  let k = MS_INTERVALS.find((iv) => iv >= minMs && iv >= step) ?? 0;
  if (k === 0) {
    kind = 1;
    k = MONTH_STEPS.find((m) => m * AVG_MONTH >= minMs) ?? 0;
    if (k === 0) {
      kind = 2;
      k = YEAR_STEPS.find((y) => y * 365.25 * DAY >= minMs) ?? 1000;
    }
  }
  const bucket = (t: number) =>
    kind === 0 ? Math.floor(t / k) : kind === 1 ? Math.floor(monthNumber(t) / k) : Math.floor(Math.floor(monthNumber(t) / 12) / k);

  let prevBucket = first > 0 ? bucket(s.time[first - 1]!) : NaN;
  let lastX = -Infinity;
  for (let i = first; i <= last; i++) {
    const b = bucket(s.time[i]!);
    if (b !== prevBucket && i > 0) {
      const x = indexToX(f.view, i, plotW);
      if (x >= 0 && x <= plotW && x - lastX >= MIN_TIME_LABEL_SPACING * 0.6 && buf.markCount < buf.markIndex.length) {
        buf.markIndex[buf.markCount++] = i;
        lastX = x;
      }
    }
    prevBucket = b;
  }
}
