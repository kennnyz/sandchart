import type { OrderSide, ReplayPendingOrder, ReplayPosition, ReplayTrade, Side } from "../backend/types";
import { chartDebug } from "./debug";
import type { Coords } from "./drawings/geometry";
import { pill } from "./drawings/label";
import type { Box } from "./drawings/registry";
import { PLUS_R } from "./plus";
import { MONO_FAMILY, type ChartTheme } from "./theme";

/** Words and number formats of the line labels (the UI's language and the instrument's scales). */
export interface LineText {
  /** Quantity ticks as text ("0.013"). */
  qty(ticks: number): string;
  /** Quote price ticks as signed money ("+1.70 USDT", "−259.88 USDT"). */
  money(ticks: number): string;
  /** "Buy limit", "Sell limit". */
  order(side: OrderSide): string;
  stop: string;
  take: string;
}

/** What the chart paints of a replay: its trades, position, orders and where the revealed bars end. */
export interface ReplayMarks {
  trades: readonly ReplayTrade[];
  /** Open time and close of the last revealed bar. */
  time: number;
  close: number;
  /** The cut: close time of the last revealed bar of the update interval; nothing at or after it is shown. */
  cut: number;
  /** The word at the cut ("Replay"). */
  label: string;
  /** The replay caught up with real time: the chart shows live data again. */
  caughtUp?: boolean;
  /** The replay follows an agent: its lines are drawn without a × or a drag. */
  readOnly?: boolean;
  /** The open position at the cut, null when flat. */
  position: ReplayPosition | null;
  /** Pending limit orders. */
  orders: readonly ReplayPendingOrder[];
  text: LineText;
}

/** Where drawings stop showing: the cut while a replay holds data back, none once it caught up (or without one). */
export function drawingCut(m: ReplayMarks | null): number | null {
  return m && !m.caughtUp ? m.cut : null;
}

export type Level = "stop" | "take";

/** A dragged level kept on its side of the close, so a drop is always a valid edit. */
export function clampLevel(side: Side, level: Level, close: number, p: number): number {
  const below = (side === "long") === (level === "stop");
  const v = below ? Math.min(p, close - 1) : Math.max(p, close + 1);
  return Math.min(Number.MAX_SAFE_INTEGER, Math.max(-Number.MAX_SAFE_INTEGER, v));
}

/** Open time of the first of `count` ascending bar times at or after `t`; null when every bar is earlier. */
export function snapStart(times: ArrayLike<number>, count: number, t: number): number | null {
  let lo = 0;
  let hi = count;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (times[mid]! < t) lo = mid + 1;
    else hi = mid;
  }
  return lo < count ? times[lo]! : null;
}

const MINUS = "−";
const FONT = `11px ${MONO_FAMILY}`;
const LABEL_H = 18;
const PAD = 5;
const GAP = 4;
const MARK_R = 3.5;
/** Width of the × at a label's right end. */
const X_W = 16;
/** A label's right edge keeps this far from the price axis: clear of the "+" at the crosshair price. */
const EDGE = 2 * PLUS_R + 6;
/** A press this close to a line grabs it. */
const LINE_HIT = 4;
/** Fill arrows: height, half width, and the gap to the candle. */
const ARROW_H = 6;
const ARROW_W = 4;
const ARROW_GAP = 4;
const DASH = [4, 3];
const DASH_DOT = [6, 3, 1, 3];
const NO_DASH: number[] = [];

/** "+2.0R", "−1.0R", "0.0R". */
export function formatR(r: number): string {
  const v = Math.abs(r).toFixed(1);
  if (v === "0.0") return "0.0R";
  return `${r > 0 ? "+" : MINUS}${v}R`;
}

/** Colour of a number by its sign only. */
function signColor(r: number, th: ChartTheme): string {
  return formatR(r) === "0.0R" ? th.fg : r > 0 ? th.up : th.down;
}

/** A label on a pill whose left edge is at `x` and vertical centre at `y`; returns its width. */
function tag(ctx: CanvasRenderingContext2D, text: string, color: string, x: number, y: number, th: ChartTheme): number {
  const w = ctx.measureText(text).width + 2 * PAD;
  pill(ctx, x, y - LABEL_H / 2, w, LABEL_H, th);
  ctx.fillStyle = color;
  ctx.fillText(text, x + PAD, y);
  return w;
}

export type LineKind = "position" | "order" | "stop" | "take";

/** A horizontal line of the position or of a pending order, with its label at the right edge. */
export interface ReplayLine {
  kind: LineKind;
  /** The pending order's id; 0 for the position's lines. */
  id: number;
  price: number;
  /** Label segments, left to right (the position's: its size, then P&L and R). */
  parts: string[];
  /** A × at the label's end: closes the position, cancels the order, removes the take. */
  x: boolean;
  /** A drag moves it (the position line drags a take out while it has none). */
  drag: boolean;
}

/** What a × or a dropped drag asks of the session. */
export type ReplayAction =
  | { kind: "close" }
  | { kind: "cancel"; id: number }
  | { kind: "modify"; id: number; price: number }
  | { kind: "protect"; stop?: number; take?: number | null };

/** The open trade: the engine's net P&L and R of the position. */
const openTrade = (m: ReplayMarks) => m.trades.find((t) => t.reason === "open" || t.reason === "unfinished");

/**
 * The lines of a replay: the position at its average entry («qty │ P&L · R ×»: the open
 * trade's net P&L and R), its stop and take, then every pending limit («Buy limit qty ×»).
 * Without a × or a drag while watching an agent or past real time.
 */
export function replayLines(m: ReplayMarks): ReplayLine[] {
  const live = !m.readOnly && !m.caughtUp;
  const out: ReplayLine[] = [];
  const p = m.position;
  if (p) {
    // The open trade's net P&L and R as the engine marks them, the same numbers the results show.
    const open = openTrade(m);
    const r = open ? ` · ${formatR(open.r)}` : "";
    const parts = [m.text.qty(p.qty), `${m.text.money(open ? open.pnl : p.unrealized)}${r}`];
    out.push({ kind: "position", id: 0, price: p.avgEntry, parts, x: live, drag: live && p.take === null });
    out.push({ kind: "stop", id: 0, price: p.stop, parts: [m.text.stop], x: false, drag: live });
    if (p.take !== null) out.push({ kind: "take", id: 0, price: p.take, parts: [m.text.take], x: live, drag: live });
  }
  for (const o of m.orders) {
    out.push({ kind: "order", id: o.id, price: o.price, parts: [`${m.text.order(o.side)} ${m.text.qty(o.qty)}`], x: live, drag: live });
  }
  return out;
}

/** A line laid out in CSS px of the price plot: its y and its label's box. */
export interface LineBox {
  line: ReplayLine;
  /** The label's vertical centre: on the line, or below the legend. */
  y: number;
  /** The line's y. */
  lineY: number;
  left: number;
  right: number;
  /** Width of each label segment (the × not counted). */
  widths: number[];
}

/**
 * Labels at the right edge of the plot; a label that would overlap one laid out before it on a
 * line a few px away moves to its left. A label on the legend's box goes below it, when that
 * stays in the plot `priceH` high (the line stays where it is).
 */
export function layoutLines(
  lines: readonly ReplayLine[],
  y: (p: number) => number,
  plotW: number,
  measure: (s: string) => number,
  legend: Box | null = null,
  priceH = Infinity,
): LineBox[] {
  const out: LineBox[] = [];
  for (const line of lines) {
    const lineY = y(line.price);
    let ly = lineY;
    const widths = line.parts.map((s) => measure(s) + 2 * PAD);
    const w = widths.reduce((a, b) => a + b, 0) + (line.x ? X_W : 0);
    let right = plotW - EDGE;
    for (let moved = true; moved; ) {
      moved = false;
      for (const b of out) {
        if (Math.abs(b.y - ly) < LABEL_H && right > b.left - GAP && right - w < b.right) {
          right = b.left - GAP;
          moved = true;
        }
      }
    }
    const below = legend ? legend.bottom + 2 + LABEL_H / 2 : 0;
    if (legend && ly - LABEL_H / 2 < legend.bottom && ly + LABEL_H / 2 > legend.top && right > legend.left && right - w < legend.right) {
      if (below + LABEL_H / 2 <= priceH) ly = below;
    }
    out.push({ line, y: ly, lineY, left: right - w, right, widths });
  }
  return out;
}

/** What of the lines is at (x, y): a × first, then the nearest line that drags (its label or the line itself). */
export function hitLines(boxes: readonly LineBox[], x: number, y: number): { line: ReplayLine; on: "x" | "line" } | null {
  const inRow = (b: LineBox) => Math.abs(y - b.y) <= LABEL_H / 2;
  for (const b of boxes) if (b.line.x && inRow(b) && x >= b.right - X_W && x <= b.right) return { line: b.line, on: "x" };
  let best: LineBox | null = null;
  for (const b of boxes) {
    if (!b.line.drag) continue;
    const near = Math.abs(y - b.lineY) <= LINE_HIT || (inRow(b) && x >= b.left && x <= b.right);
    if (near && (!best || Math.abs(y - b.lineY) < Math.abs(y - best.lineY))) best = b;
  }
  return best && { line: best.line, on: "line" };
}

/** A line being dragged: the stop or take of the position opened at `entryTime`, or pending order `id`. */
interface Drag {
  kind: "stop" | "take" | "order";
  id: number;
  entryTime: number | null;
  price: number;
  moved: boolean;
  /** Dropped and sent: drawn at its new price until the engine's answer comes. */
  dropped: boolean;
  /** The engine took the command; the next marks carry its answer. */
  settled: boolean;
  /** The level as the engine had it when dropped. */
  from: number | null | undefined;
}

/** Where the engine has the level `d` moves: undefined once its order or position is gone. */
function levelOf(m: ReplayMarks | null, d: Drag, entryTime: number | null): number | null | undefined {
  if (!m) return undefined;
  if (d.kind === "order") return m.orders.find((o) => o.id === d.id)?.price;
  const p = m.position;
  return p && entryTime === d.entryTime ? p[d.kind] : undefined;
}

/**
 * Paints a replay on the chart (on the base layer: it changes only with the bars, the view or a
 * drag, never with a mouse move): closed trades from entry to exit, a marker for every fill, and
 * the position and pending orders as lines whose × and drags become commands. Marks the bar under
 * the mouse while a start is picked (on the overlay).
 */
export class ReplayLayer {
  private marks: ReplayMarks | null = null;
  private drag: Drag | null = null;
  /** The labels as last painted, for hit-testing. */
  private boxes: LineBox[] = [];
  /** Price axis tags as last painted. */
  private tags: { price: number; color: string }[] = [];

  /**
   * New marks (a step, a command). A drag goes on while its position or order is still there,
   * a level kept on its side of the new close. A dropped level stays where it was dropped until
   * these marks show it there, or the engine has answered.
   */
  set(m: ReplayMarks | null): void {
    this.marks = m;
    if (!m) this.boxes = [];
    const d = this.drag;
    if (!d) return;
    if (d.dropped) {
      const now = levelOf(m, d, this.entryTime());
      if (d.settled || now === undefined || now === d.price) this.drag = null;
      return;
    }
    if (d.kind === "order") {
      if (!m?.orders.some((o) => o.id === d.id)) this.drag = null;
      return;
    }
    const p = m?.position;
    if (!m || !p || this.entryTime() !== d.entryTime) this.drag = null;
    else d.price = clampLevel(p.side, d.kind, m.close, d.price);
  }

  /** Entry time of the open trade, if any. */
  private entryTime(): number | null {
    return this.marks?.trades.find((t) => t.reason === "open")?.entryTime ?? null;
  }

  /** The lines as drawn now: a dragged one at its dragged price, a take dragged out of the entry line added. */
  lines(): ReplayLine[] {
    const m = this.marks;
    if (!m) return [];
    const out = replayLines(m);
    const d = this.drag;
    if (!d) return out;
    const i = out.findIndex((l) => l.kind === d.kind && l.id === d.id);
    if (i >= 0) out[i] = { ...out[i]!, price: d.price };
    else if (d.kind === "take") out.push({ kind: "take", id: 0, price: d.price, parts: [m.text.take], x: false, drag: true });
    return out;
  }

  /** The × or the dragging line at (x, y) in CSS px of the price plot, if any. */
  hitAt(x: number, y: number): { line: ReplayLine; on: "x" | "line" } | null {
    return this.marks ? hitLines(this.boxes, x, y) : null;
  }

  /** The command of a press on the × of `line`. */
  press(line: ReplayLine): ReplayAction {
    if (line.kind === "position") return { kind: "close" };
    if (line.kind === "order") return { kind: "cancel", id: line.id };
    return { kind: "protect", take: null };
  }

  startDrag(line: ReplayLine): void {
    // The entry line of a position without a take drags a new take out of it.
    const kind = line.kind === "position" ? "take" : line.kind;
    this.drag = { kind, id: line.id, entryTime: this.entryTime(), price: line.price, moved: false, dropped: false, settled: false, from: undefined };
  }

  /** Moves the dragged line to `price`; a stop or take kept on its side of the close (as the engine checks it). */
  moveDrag(price: number): void {
    const d = this.drag;
    const m = this.marks;
    if (!d || !m || d.dropped) return;
    d.moved = true;
    const p = m.position;
    d.price = d.kind === "order" || !p ? price : clampLevel(p.side, d.kind, m.close, price);
  }

  /**
   * Ends a drag; returns its command, or null when nothing was dragged or nothing changed. A level
   * with a command stays drawn where it was dropped (its × too) until `settle` and the next marks.
   */
  endDrag(): ReplayAction | null {
    const d = this.drag;
    const m = this.marks;
    this.drag = null;
    if (!d || !m || !d.moved || d.dropped) return null;
    let action: ReplayAction | null = null;
    if (d.kind === "order") {
      const o = m.orders.find((o) => o.id === d.id);
      if (o && o.price !== d.price) action = { kind: "modify", id: d.id, price: d.price };
    } else {
      const p = m.position;
      if (p && p[d.kind] !== d.price) action = d.kind === "stop" ? { kind: "protect", stop: d.price } : { kind: "protect", take: d.price };
    }
    if (action) this.drag = { ...d, dropped: true, from: levelOf(m, d, this.entryTime()) };
    return action;
  }

  /**
   * The command of a drop has run: taken, its answer comes with the next marks; refused, the level
   * goes back at once. True when the lines changed.
   */
  settle(taken: boolean): boolean {
    const d = this.drag;
    if (!d?.dropped) return false;
    // Taken with no answer shown yet (the engine's level is still the old one): the next marks bring it.
    if (taken && levelOf(this.marks, d, this.entryTime()) === d.from) {
      d.settled = true;
      return false;
    }
    this.drag = null;
    return true;
  }

  get dragging(): boolean {
    return this.drag !== null && !this.drag.dropped;
  }

  /** The lines' prices (as drawn) to tag on the price axis. */
  axisPrices(): number[] {
    return this.lines().map((l) => l.price);
  }

  /** The axis tags of the last paint, with their lines' colours. */
  axisTags(): readonly { price: number; color: string }[] {
    return this.tags;
  }

  /**
   * Prices autoscale keeps in view: the position's entry, stop and take as the engine has them.
   * Not the dragged ones: the scale would move under the pointer and run away with it.
   */
  scalePrices(): number[] {
    const p = this.marks?.position;
    if (!p) return [];
    return p.take === null ? [p.avgEntry, p.stop] : [p.avgEntry, p.stop, p.take];
  }

  /** On the base layer after the drawings; `c` maps this frame. */
  paintBase(ctx: CanvasRenderingContext2D, c: Coords, dpr: number, th: ChartTheme, legend: Box | null = null): void {
    const m = this.marks;
    const debug = chartDebug();
    if (debug) {
      debug.replayHandles = null;
      debug.replayClosed = 0;
      debug.replayLines = [];
      debug.replayFills = 0;
    }
    this.boxes = [];
    this.tags = [];
    if (!m || c.count === 0 || c.plotW <= 0 || c.priceH <= 0) return;
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.beginPath();
    ctx.rect(0, 0, c.plotW, c.priceH);
    ctx.clip();
    ctx.font = FONT;
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";

    // The cut: halfway between the last revealed bar and the next one.
    const cut = (c.x(m.time) + c.x(c.addBars(m.time, 1))) / 2;
    ctx.strokeStyle = th.muted;
    ctx.lineWidth = 1;
    ctx.setLineDash(DASH);
    ctx.beginPath();
    ctx.moveTo(Math.round(cut) + 0.5, 0);
    ctx.lineTo(Math.round(cut) + 0.5, c.priceH);
    ctx.stroke();
    ctx.setLineDash(NO_DASH);
    const w = ctx.measureText(m.label).width + 2 * PAD;
    // At the foot of the line, clear of the trade labels at the top.
    tag(ctx, m.label, th.fg, Math.min(cut + GAP, c.plotW - w - 2), c.priceH - LABEL_H / 2 - 6, th);

    for (const t of m.trades) {
      if (t.reason !== "open" && t.reason !== "unfinished" && this.paintClosed(ctx, t, c, th) && debug) debug.replayClosed++;
    }
    this.paintFills(ctx, m, c, th);
    this.paintLines(ctx, c, th, legend);
    ctx.restore();
  }

  /** The start under the mouse while picking: a line on its bar and the bars after it dimmed. */
  paintPick(ctx: CanvasRenderingContext2D, x: number, plotW: number, plotH: number, dpr: number, th: ChartTheme): void {
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.beginPath();
    ctx.rect(0, 0, plotW, plotH);
    ctx.clip();
    ctx.fillStyle = th.bg;
    ctx.globalAlpha = 0.55;
    ctx.fillRect(x, 0, plotW - x, plotH);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = th.fg;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(x, 0);
    ctx.lineTo(x, plotH);
    ctx.stroke();
    ctx.restore();
  }

  /** Average entry and exit marks joined by a line, and the trade's R (the engine's) at the exit; false when culled. */
  private paintClosed(ctx: CanvasRenderingContext2D, t: ReplayTrade, c: Coords, th: ChartTheme): boolean {
    if (t.exitTime === null || t.exitPrice === null) return false;
    const x0 = c.x(t.entryTime);
    const x1 = c.x(t.exitTime);
    if (x1 < -100 || x0 > c.plotW + 100) return false;
    const y0 = c.y(t.entryPrice);
    const y1 = c.y(t.exitPrice);
    ctx.strokeStyle = th.muted;
    ctx.lineWidth = 1;
    ctx.setLineDash(DASH);
    ctx.beginPath();
    ctx.moveTo(x0, y0);
    ctx.lineTo(x1, y1);
    ctx.stroke();
    ctx.setLineDash(NO_DASH);
    for (const [x, y] of [
      [x0, y0],
      [x1, y1],
    ] as const) {
      ctx.beginPath();
      ctx.arc(x, y, MARK_R, 0, Math.PI * 2);
      ctx.fillStyle = th.fg;
      ctx.fill();
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = th.bg;
      ctx.stroke();
    }
    const w = tag(ctx, formatR(t.r), signColor(t.r, th), x1 + MARK_R + GAP, y1, th);
    if (t.ambiguous) tag(ctx, "?", th.fg, x1 + MARK_R + 2 * GAP + w, y1, th);
    return true;
  }

  /**
   * An arrow and the quantity on the bar holding every fill: a buy under the low pointing up, a
   * sell over the high pointing down; more fills on one bar and side stack away from it.
   */
  private paintFills(ctx: CanvasRenderingContext2D, m: ReplayMarks, c: Coords, th: ChartTheme): void {
    const debug = chartDebug();
    const stacked = new Map<string, number>();
    ctx.textAlign = "center";
    for (const t of m.trades) {
      for (const f of t.fills) {
        // The bar of the chart's timeframe that holds the base candle the fill was on.
        const i = Math.floor(c.index(f.time));
        // Clear of the bar as drawn; the label keeps the real fill price.
        const bar = c.extent(i);
        if (!bar) continue;
        const x = c.x(c.timeAt(i));
        if (x < -50 || x > c.plotW + 50) continue;
        const buy = f.side === "buy";
        const key = `${i}${f.side}`;
        const k = stacked.get(key) ?? 0;
        stacked.set(key, k + 1);
        const dir = buy ? 1 : -1;
        const tip = (buy ? c.y(bar[1]) : c.y(bar[0])) + dir * (ARROW_GAP + k * (ARROW_H + LABEL_H + 2));
        ctx.fillStyle = buy ? th.up : th.down;
        ctx.beginPath();
        ctx.moveTo(x, tip);
        ctx.lineTo(x - ARROW_W, tip + dir * ARROW_H);
        ctx.lineTo(x + ARROW_W, tip + dir * ARROW_H);
        ctx.closePath();
        ctx.fill();
        const q = m.text.qty(f.qty);
        const qw = ctx.measureText(q).width + 2 * PAD;
        const qy = tip + dir * (ARROW_H + 1 + LABEL_H / 2);
        pill(ctx, x - qw / 2, qy - LABEL_H / 2, qw, LABEL_H, th);
        ctx.fillStyle = buy ? th.up : th.down;
        ctx.fillText(q, x, qy);
        if (debug) debug.replayFills++;
      }
    }
    ctx.textAlign = "left";
  }

  /** The position and order lines across the plot, their labels at the right edge. */
  private paintLines(ctx: CanvasRenderingContext2D, c: Coords, th: ChartTheme, legend: Box | null): void {
    const m = this.marks!;
    const boxes = layoutLines(this.lines(), (p) => c.y(p), c.plotW, (s) => ctx.measureText(s).width, legend, c.priceH);
    this.boxes = boxes;
    const debug = chartDebug();
    for (const b of boxes) {
      const l = b.line;
      const color = l.kind === "stop" ? th.down : l.kind === "take" ? th.up : th.order;
      this.tags.push({ price: l.price, color });
      if (b.lineY < -LABEL_H || b.lineY > c.priceH + LABEL_H) continue;
      // The line, never through the legend's text.
      const y = Math.round(b.lineY) + 0.5;
      ctx.save();
      if (legend) {
        ctx.beginPath();
        ctx.rect(0, 0, c.plotW, c.priceH);
        ctx.rect(legend.left, legend.top, legend.right - legend.left, legend.bottom - legend.top);
        ctx.clip("evenodd");
      }
      ctx.strokeStyle = color;
      ctx.lineWidth = 1;
      ctx.setLineDash(l.kind === "order" ? DASH_DOT : NO_DASH);
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(c.plotW, y);
      ctx.stroke();
      ctx.restore();
      // The label: an opaque pill; the position's size on the line's colour, the other segments
      // on the chart ground, written in the line's colour (P&L by its sign); a × at the end.
      const top = Math.round(b.y - LABEL_H / 2);
      pill(ctx, b.left, top, b.right - b.left, LABEL_H, th);
      let x = b.left;
      l.parts.forEach((s, k) => {
        const w = b.widths[k]!;
        if (k > 0) {
          ctx.fillStyle = color;
          ctx.fillRect(x, top, 1, LABEL_H);
        }
        if (k === 0 && l.kind === "position") {
          ctx.fillStyle = color;
          ctx.fillRect(x, top, w, LABEL_H);
          ctx.fillStyle = th.bg;
        } else ctx.fillStyle = l.kind === "position" ? signColor(openTrade(m)?.pnl ?? m.position!.unrealized, th) : color;
        ctx.fillText(s, x + PAD, b.y);
        x += w;
      });
      if (l.x) {
        ctx.fillStyle = color;
        ctx.fillRect(x, top, 1, LABEL_H);
        ctx.strokeStyle = th.fg;
        ctx.lineWidth = 1.25;
        const cx = x + X_W / 2;
        ctx.beginPath();
        ctx.moveTo(cx - 3, b.y - 3);
        ctx.lineTo(cx + 3, b.y + 3);
        ctx.moveTo(cx + 3, b.y - 3);
        ctx.lineTo(cx - 3, b.y + 3);
        ctx.stroke();
      }
      ctx.strokeStyle = color;
      ctx.lineWidth = 1;
      ctx.strokeRect(b.left + 0.5, top + 0.5, b.right - b.left - 1, LABEL_H - 1);
      if (debug) {
        const grab = l.drag ? { x: (b.left + b.right) / 2, y: b.y } : null;
        const close = l.x ? { x: b.right - X_W / 2, y: b.y } : null;
        debug.replayLines.push({ kind: l.kind, id: l.id, y: b.lineY, text: l.parts.join(" │ "), close, grab });
        if (grab && (l.kind === "stop" || l.kind === "take")) {
          debug.replayHandles ??= { stop: grab, take: null };
          debug.replayHandles[l.kind] = grab;
        }
      }
    }
  }
}
