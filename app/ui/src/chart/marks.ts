import type { DrawingBody, MarkDrawing, MarkNote } from "../backend/types";
import { chartDebug } from "./debug";
import { tickLineEnds, tickLineVisible, type Coords } from "./drawings/geometry";
import { pill } from "./drawings/label";
import type { Box, Look } from "./drawings/registry";
import { rectTool, type RectGeom } from "./drawings/tools/rect";
import { trendTool, type TrendGeom } from "./drawings/tools/trend";
import { SANS_FAMILY, type ChartTheme } from "./theme";

/** What a replay's marks put on the chart at the shown cut: the agent's drawings and notes. */
export interface ChartMarks {
  drawings: readonly MarkDrawing[];
  notes: readonly MarkNote[];
  /** The time of the note picked in the results (its marker and bar are highlighted); null for none. */
  focus: number | null;
}

/**
 * The palette slot of the agent's marks. Every slot is some built-in's default colour; slot 5 is
 * only MACD's line, which lives in its own pane, never on the price plot where the marks are.
 */
export const AGENT_SLOT = 5;
const WIDTH = 1.5;
const DASH = [5, 4];
const NO_DASH: number[] = [];
const FONT = `11px ${SANS_FAMILY}`;
const LABEL_H = 18;
const PAD = 6;
const GAP = 4;
/** Half the diagonal of a note marker (a diamond about 9 px tall); a focused one is larger. */
const DIAMOND = 4.5;
const DIAMOND_FOCUS = 6.5;
/** Gap between the bar's low and the note marker's centre. */
const BELOW_LOW = 10;
/** How near the pointer must be to a line, a zone's border or a marker to hover it (CSS px). */
const HOVER = 5;

/**
 * The tool body that paints a mark's shape: a level is a ray from `from` (the open time of the bar
 * it was drawn at, the one closing at `since`), a zone a rect.
 */
export function markBody(d: MarkDrawing, from = d.since - 1): Extract<DrawingBody, { kind: "trend" | "rect" }> {
  const s = d.shape;
  if (s.shape === "level") {
    return { kind: "trend", a: { t: from, p: s.p }, b: { t: from + 1, p: s.p }, extendLeft: false, extendRight: true };
  }
  if (s.shape === "trend") return { kind: "trend", a: s.a, b: s.b, extendLeft: false, extendRight: s.extendRight };
  return { kind: "rect", a: s.a, b: s.b, extendRight: s.extendRight };
}

/** The screen geometry of a mark: the tools' own, so a change of a tool's layout breaks this at build time. */
export type MarkGeom = { kind: "line"; g: TrendGeom } | { kind: "zone"; g: RectGeom };

export function markGeom(d: MarkDrawing, c: Coords): MarkGeom {
  // A level starts at the chart bar that holds the moment before its cut: the bar the agent saw.
  const body = markBody(d, c.timeAt(Math.floor(c.index(d.since - 1) + 1e-9)));
  return body.kind === "trend" ? { kind: "line", g: trendTool.layout(body, c) } : { kind: "zone", g: rectTool.layout(body, c) };
}

/** A note's text for a tooltip: at most `max` characters, then "…". */
export function clip(text: string, max: number): string {
  const chars = [...text];
  return chars.length > max ? `${chars.slice(0, max - 1).join("")}…` : text;
}

/** Where a label points, in CSS px of the price plot: its pill ends left of `x` when `right`, else starts right of it. */
export interface LabelSpot {
  x: number;
  y: number;
  right: boolean;
}

interface Plot {
  x(t: number): number;
  y(p: number): number;
  plotW: number;
  priceH: number;
}

const inPlot = (x: number, y: number, c: Plot) => x >= 0 && x <= c.plotW && y >= 0 && y <= c.priceH;

/**
 * Where a drawing's label goes, or null when what it labels is out of view (a label never floats
 * without its shape). A level's at the right edge on its line; a trend's at its later anchor and a
 * zone's at the later side of its top edge, or, with that point out of view but the shape in it,
 * at the right end of what is visible.
 */
export function labelSpot(d: MarkDrawing, m: MarkGeom, c: Plot): LabelSpot | null {
  const s = d.shape;
  if (m.kind === "line") {
    const seg = tickLineEnds(m.g);
    if (!seg) return null;
    if (s.shape === "level") return { x: c.plotW, y: seg[1], right: true };
    if (s.shape === "trend") {
      const later = s.a.t >= s.b.t ? s.a : s.b;
      const x = c.x(later.t);
      const y = c.y(later.p);
      if (inPlot(x, y, c)) return { x, y, right: false };
    }
    const [x0, y0, x1, y1] = seg;
    return x1 >= x0 ? { x: x1, y: y1, right: true } : { x: x0, y: y0, right: true };
  }
  const r = m.g;
  if (r.right < 0 || r.left > c.plotW || r.bottom < 0 || r.top > c.priceH) return null;
  const x = s.shape === "zone" ? c.x((s.a.t >= s.b.t ? s.a : s.b).t) : r.right;
  if (inPlot(x, r.top, c)) return { x, y: r.top, right: false };
  return { x: Math.min(r.right, c.plotW), y: Math.min(Math.max(r.top, 0), c.priceH), right: true };
}

const overlaps = (a: Box, b: Box) => a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;

/**
 * The pill's top-left for a label `w` wide at `spot`: inside the plot, below the legend when it
 * would sit in it and there is room, and moved left along its line past any `taken` box (the
 * replay's cut tag, a trade's labels, another label); null when no place on the line is free.
 */
export function pillAt(
  spot: LabelSpot,
  w: number,
  plotW: number,
  priceH: number,
  legend: Box | null,
  taken: readonly Box[] = [],
): { x: number; y: number } | null {
  let x = Math.min(Math.max(spot.right ? spot.x - w - GAP : spot.x + GAP, 2), Math.max(2, plotW - w - 2));
  let y = Math.min(Math.max(spot.y - LABEL_H - 2, 2), priceH - LABEL_H - 2);
  const box = () => ({ left: x, top: y, right: x + w, bottom: y + LABEL_H });
  if (legend && overlaps(box(), legend) && legend.bottom + 2 + LABEL_H <= priceH) y = legend.bottom + 2;
  // Each move goes left of one box, so there is at most one move per box.
  for (let i = 0; i <= taken.length; i++) {
    const hit = taken.find((b) => overlaps(box(), b));
    if (!hit) return { x, y };
    x = hit.left - w - GAP;
    if (x < 2) return null;
  }
  return null;
}

/** A note marker: a small diamond with a dark outline, so it reads over indicator lines and candles. */
function diamond(ctx: CanvasRenderingContext2D, x: number, y: number, r: number, fill: string, edge: string): void {
  ctx.beginPath();
  ctx.moveTo(x, y - r);
  ctx.lineTo(x + r, y);
  ctx.lineTo(x, y + r);
  ctx.lineTo(x - r, y);
  ctx.closePath();
  ctx.fillStyle = fill;
  ctx.fill();
  ctx.lineWidth = 1.5;
  ctx.strokeStyle = edge;
  ctx.stroke();
}

/** A dark outline in both themes: the dark one's background, the light one's text colour. */
function outline(th: ChartTheme): string {
  const m = /^#([0-9a-f]{6})$/i.exec(th.bg);
  const light = m ? parseInt(m[1]!.slice(0, 2), 16) + parseInt(m[1]!.slice(2, 4), 16) + parseInt(m[1]!.slice(4, 6), 16) > 3 * 128 : false;
  return light ? th.fg : th.bg;
}

/** What the pointer is over: the notes of one bar, or one of the agent's drawings (display only). */
export type MarksHover =
  | { kind: "notes"; x: number; y: number; notes: MarkNote[] }
  | { kind: "drawing"; id: string; x: number; y: number; label: string | null };

/** Whether (x, y) is on a zone's border band (its edges, ± HOVER px), not deep inside it. */
function onBorder(g: RectGeom, x: number, y: number): boolean {
  const inX = x >= g.left - HOVER && x <= g.right + HOVER;
  const inY = y >= g.top - HOVER && y <= g.bottom + HOVER;
  const nearX = Math.abs(x - g.left) <= HOVER || (!g.extend && Math.abs(x - g.right) <= HOVER);
  const nearY = Math.abs(y - g.top) <= HOVER || Math.abs(y - g.bottom) <= HOVER;
  return (inX && nearY) || (inY && nearX);
}

/**
 * Paints a replay's marks with the drawing tools' own painters, in the agent's colour and dashed,
 * each label on a pill, and a diamond under each bar that has notes. It takes no input: the marks
 * are not drawings, so they cannot be selected, moved, undone or saved. `hoverAt` only says what
 * is under the pointer, for a tooltip.
 */
export class MarksLayer {
  private marks: ChartMarks | null = null;
  /** The HTML legend's box over the plot (CSS px): no mark is drawn in it, and labels keep out of it. */
  private legend: Box | null = null;
  /** "Hide all drawings" is on: the agent's drawings hide too (its notes stay). */
  private hidden = false;
  /** What the last frame drew, for the labels, the axis tags and the hover. */
  private drawn: { d: MarkDrawing; m: MarkGeom }[] = [];
  private markers: { x: number; y: number; notes: MarkNote[] }[] = [];
  private pills: { box: Box; d: MarkDrawing }[] = [];

  set(m: ChartMarks | null): void {
    this.marks = m;
  }

  /** Returns whether it changed. */
  setLegend(b: Box | null): boolean {
    const a = this.legend;
    if (a === b || (a && b && a.left === b.left && a.top === b.top && a.right === b.right && a.bottom === b.bottom)) return false;
    this.legend = b;
    return true;
  }

  legendBox(): Box | null {
    return this.legend;
  }

  setHidden(on: boolean): void {
    this.hidden = on;
  }

  /** Lines, zones and note markers, on the base layer under the replay's trades. */
  paintBase(ctx: CanvasRenderingContext2D, c: Coords, dpr: number, th: ChartTheme): void {
    this.drawn = [];
    this.markers = [];
    this.pills = [];
    const m = this.marks;
    const debug = chartDebug();
    if (debug) {
      debug.marks = { drawings: [], notes: 0, levels: [], labels: [] };
      debug.noteMarkers = [];
    }
    if (!m || c.count === 0 || c.plotW <= 0 || c.priceH <= 0) return;
    const color = th.indicatorPalette[AGENT_SLOT] ?? th.fg;
    const look: Look = { color, width: WIDTH, dash: true, dpr, theme: th };
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    // The plot, less the legend's box: no line strikes through the legend's text.
    ctx.beginPath();
    ctx.rect(0, 0, c.plotW, c.priceH);
    const lg = this.legend;
    if (lg) ctx.rect(lg.left, lg.top, lg.right - lg.left, lg.bottom - lg.top);
    ctx.clip("evenodd");
    if (!this.hidden) {
      for (const d of m.drawings) {
        const mg = markGeom(d, c);
        ctx.strokeStyle = color;
        ctx.fillStyle = color;
        ctx.lineWidth = WIDTH;
        ctx.setLineDash(DASH);
        if (mg.kind === "line") trendTool.paint(ctx, mg.g, look);
        else rectTool.paint(ctx, mg.g, look);
        ctx.setLineDash(NO_DASH);
        this.drawn.push({ d, m: mg });
        debug?.marks.drawings.push(d.id);
        if (d.shape.shape === "level") debug?.marks.levels.push({ id: d.id, y: c.y(d.shape.p) });
      }
    }
    // One marker per bar, for every note on it, oldest first.
    const byBar = new Map<number, MarkNote[]>();
    for (const n of m.notes) {
      const i = Math.floor(c.index(n.time - 1) + 1e-9);
      const list = byBar.get(i);
      if (list) list.push(n);
      else byBar.set(i, [n]);
    }
    for (const [i, notes] of byBar) {
      const prices = c.extent(i);
      if (!prices) continue;
      const x = c.x(c.timeAt(i));
      if (x < -DIAMOND || x > c.plotW + DIAMOND) continue;
      const y = Math.min(c.y(prices[1]) + BELOW_LOW, c.priceH - DIAMOND_FOCUS - 2);
      const focused = m.focus !== null && notes.some((n) => n.time === m.focus);
      if (focused) {
        // The picked note's bar, marked as the crosshair marks a bar, and a ring round its marker.
        ctx.strokeStyle = th.muted;
        ctx.lineWidth = 1;
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(Math.round(x) + 0.5, 0);
        ctx.lineTo(Math.round(x) + 0.5, c.priceH);
        ctx.stroke();
        ctx.setLineDash(NO_DASH);
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.arc(x, y, DIAMOND_FOCUS + 3, 0, Math.PI * 2);
        ctx.strokeStyle = color;
        ctx.stroke();
      }
      diamond(ctx, x, y, focused ? DIAMOND_FOCUS : DIAMOND, color, outline(th));
      this.markers.push({ x, y, notes });
      debug?.noteMarkers.push({ x, y, focused });
    }
    if (debug) debug.marks.notes = this.markers.length;
    ctx.restore();
  }

  /** The labels, after the replay's own: each moves along its line past `taken` (the boxes the replay just painted). */
  paintLabels(ctx: CanvasRenderingContext2D, c: Coords, dpr: number, th: ChartTheme, taken: readonly Box[]): void {
    if (this.drawn.length === 0) return;
    const color = th.indicatorPalette[AGENT_SLOT] ?? th.fg;
    const debug = chartDebug();
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.beginPath();
    ctx.rect(0, 0, c.plotW, c.priceH);
    ctx.clip();
    ctx.font = FONT;
    ctx.textBaseline = "middle";
    ctx.textAlign = "left";
    const used: Box[] = [...taken];
    for (const { d, m } of this.drawn) {
      if (!d.label) continue;
      const spot = labelSpot(d, m, c);
      if (!spot) continue;
      const w = ctx.measureText(d.label).width + 2 * PAD;
      const at = pillAt(spot, w, c.plotW, c.priceH, this.legend, used);
      if (!at) continue;
      pill(ctx, at.x, at.y, w, LABEL_H, th);
      ctx.fillStyle = color;
      ctx.fillText(d.label, at.x + PAD, at.y + LABEL_H / 2);
      const box = { left: at.x, top: at.y, right: at.x + w, bottom: at.y + LABEL_H };
      used.push(box);
      this.pills.push({ box, d });
      debug?.marks.labels.push({ id: d.id, x: at.x, y: at.y, w, h: LABEL_H });
    }
    ctx.restore();
  }

  /** Prices of the agent's levels in view, to tag on the price axis. */
  axisPrices(): number[] {
    return this.drawn.flatMap(({ d, m }) => (d.shape.shape === "level" && m.kind === "line" && tickLineVisible(m.g) ? [d.shape.p] : []));
  }

  /** What is under (x, y) in CSS px of the plot: a bar's notes first, then a drawing's label, line or zone border. */
  hoverAt(x: number, y: number): MarksHover | null {
    for (const mk of this.markers) {
      if (Math.abs(x - mk.x) + Math.abs(y - mk.y) <= DIAMOND + HOVER) return { kind: "notes", x: mk.x, y: mk.y, notes: mk.notes };
    }
    for (const p of this.pills) {
      const b = p.box;
      if (x >= b.left && x <= b.right && y >= b.top && y <= b.bottom) return { kind: "drawing", id: p.d.id, x, y, label: p.d.label };
    }
    for (let i = this.drawn.length - 1; i >= 0; i--) {
      const { d, m } = this.drawn[i]!;
      const on = m.kind === "line" ? trendTool.hitTest(m.g, x, y, HOVER) : onBorder(m.g, x, y);
      if (on) return { kind: "drawing", id: d.id, x, y, label: d.label };
    }
    return null;
  }
}
