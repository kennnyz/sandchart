import type { DrawingBody, MarkDrawing, MarkNote } from "../backend/types";
import { chartDebug } from "./debug";
import type { Coords } from "./drawings/geometry";
import { pill } from "./drawings/label";
import { toolFor, type Box, type Look } from "./drawings/registry";
import { SANS_FAMILY, type ChartTheme } from "./theme";

/** What a replay's marks put on the chart at the shown cut: the agent's drawings and notes. */
export interface ChartMarks {
  drawings: readonly MarkDrawing[];
  notes: readonly MarkNote[];
}

/** The palette slot of the agent's marks: not the default drawing colour (slot 0) nor a built-in indicator's (0, 1, 3, 4, 7). */
export const AGENT_SLOT = 6;
const WIDTH = 1.5;
const DASH = [5, 4];
const NO_DASH: number[] = [];
const FONT = `11px ${SANS_FAMILY}`;
const LABEL_H = 18;
const PAD = 6;
const GAP = 4;
const MARKER_R = 3.5;
/** Gap between the bar's low and the note marker's centre. */
const BELOW_LOW = 10;
const NOTE_HIT = 7;
const NOTE_CHARS = 80;
const TOOLTIP_H = 22;

/** The drawing tool body that paints a mark's shape: a level is an hline, a zone a rect. */
export function markBody(d: MarkDrawing): DrawingBody {
  const s = d.shape;
  if (s.shape === "level") return { kind: "hline", p: s.p };
  if (s.shape === "trend") return { kind: "trend", a: s.a, b: s.b, extendLeft: false, extendRight: s.extendRight };
  return { kind: "rect", a: s.a, b: s.b, extendRight: s.extendRight };
}

/** One line of a note for a tooltip: its first non-empty line, cut to NOTE_CHARS. */
export function noteLine(text: string): string {
  const line = text.split("\n").find((l) => l.trim() !== "") ?? "";
  const chars = [...line];
  return chars.length > NOTE_CHARS ? `${chars.slice(0, NOTE_CHARS - 1).join("")}…` : line;
}

/**
 * Paints a replay's marks on the base layer with the drawing tools' own painters, in the agent's
 * colour and dashed, each with its label on a pill; and a marker under each note's bar, whose
 * text shows on the overlay while the mouse is on it. Nothing here takes input: the marks are
 * not drawings, so they cannot be selected, moved, undone or saved.
 */
export class MarksLayer {
  private marks: ChartMarks | null = null;
  /** Note markers of the last frame (CSS px of the price plot). */
  private notes: { x: number; y: number; note: MarkNote }[] = [];

  /** The box of the HTML legend over the plot (CSS px): label pills keep out of it. */
  private avoid: Box | null = null;

  set(m: ChartMarks | null): void {
    this.marks = m;
  }

  /** Returns whether it changed. */
  setAvoid(b: Box | null): boolean {
    const a = this.avoid;
    if (a === b || (a && b && a.left === b.left && a.top === b.top && a.right === b.right && a.bottom === b.bottom)) return false;
    this.avoid = b;
    return true;
  }

  paintBase(ctx: CanvasRenderingContext2D, c: Coords, dpr: number, th: ChartTheme): void {
    this.notes = [];
    const m = this.marks;
    const debug = chartDebug();
    if (debug) debug.marks = { drawings: [], notes: 0, levels: [], labels: [] };
    if (!m || c.count === 0 || c.plotW <= 0 || c.priceH <= 0) return;
    const color = th.indicatorPalette[AGENT_SLOT] ?? th.fg;
    const look: Look = { color, width: WIDTH, dash: true, dpr, theme: th };
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.beginPath();
    ctx.rect(0, 0, c.plotW, c.priceH);
    ctx.clip();
    ctx.font = FONT;
    ctx.textBaseline = "middle";
    ctx.textAlign = "left";
    for (const d of m.drawings) {
      const body = markBody(d);
      const tool = toolFor(body.kind);
      if (!tool) continue;
      const g = tool.layout(body, c);
      ctx.strokeStyle = color;
      ctx.fillStyle = color;
      ctx.lineWidth = WIDTH;
      ctx.setLineDash(DASH);
      tool.paint(ctx, g, look);
      ctx.setLineDash(NO_DASH);
      const spot = d.label ? labelSpot(d, g, c) : null;
      if (d.label && spot) {
        const w = ctx.measureText(d.label).width + 2 * PAD;
        const at = pillAt(spot, w, c.plotW, c.priceH, this.avoid);
        pill(ctx, at.x, at.y, w, LABEL_H, th);
        ctx.fillStyle = color;
        ctx.fillText(d.label, at.x + PAD, at.y + LABEL_H / 2);
        debug?.marks.labels.push({ id: d.id, x: at.x, y: at.y, w, h: LABEL_H });
      }
      debug?.marks.drawings.push(d.id);
      if (d.shape.shape === "level") debug?.marks.levels.push({ id: d.id, y: c.y(d.shape.p) });
    }
    for (const n of m.notes) {
      const i = Math.floor(c.index(n.time - 1) + 1e-9);
      const prices = c.prices(i);
      if (!prices) continue;
      const x = c.x(c.timeAt(i));
      if (x < -MARKER_R || x > c.plotW + MARKER_R) continue;
      const y = Math.min(c.y(prices[2]) + BELOW_LOW, c.priceH - MARKER_R - 2);
      ctx.beginPath();
      ctx.arc(x, y, MARKER_R, 0, Math.PI * 2);
      ctx.fillStyle = color;
      ctx.fill();
      ctx.lineWidth = 1.5;
      ctx.strokeStyle = th.bg;
      ctx.stroke();
      this.notes.push({ x, y, note: n });
    }
    if (debug) debug.marks.notes = this.notes.length;
    if (debug) debug.noteMarkers = this.notes.map((n) => ({ x: n.x, y: n.y }));
    ctx.restore();
  }

  /** The text of the note under the mouse, above its marker (as the note tool shows its own). */
  paintOverlay(ctx: CanvasRenderingContext2D, mouse: { x: number; y: number } | null, plotW: number, dpr: number, th: ChartTheme): void {
    if (!mouse) return;
    const hit = this.notes.find((n) => Math.hypot(n.x - mouse.x, n.y - mouse.y) <= NOTE_HIT);
    if (!hit) return;
    const line = noteLine(hit.note.text);
    ctx.save();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.font = `12px ${SANS_FAMILY}`;
    const w = ctx.measureText(line).width + 2 * 7;
    const x = Math.min(Math.max(hit.x - w / 2, 2), Math.max(2, plotW - w - 2));
    const above = hit.y - MARKER_R - 6 - TOOLTIP_H;
    const y = above >= 2 ? above : hit.y + MARKER_R + 6;
    pill(ctx, x, y, w, TOOLTIP_H, th);
    ctx.fillStyle = th.fg;
    ctx.textAlign = "left";
    ctx.textBaseline = "middle";
    ctx.fillText(line, x + 7, y + TOOLTIP_H / 2);
    ctx.restore();
  }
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
 * at the right end of what is visible. `g` is the tool's geometry of this frame.
 */
export function labelSpot(d: MarkDrawing, g: unknown, c: Plot): LabelSpot | null {
  const s = d.shape;
  if (s.shape === "level") {
    const y = c.y(s.p);
    return y >= 0 && y <= c.priceH ? { x: c.plotW, y, right: true } : null;
  }
  const later = s.a.t >= s.b.t ? s.a : s.b;
  if (s.shape === "trend") {
    const seg = (g as { seg: [number, number, number, number] | null }).seg;
    if (!seg) return null;
    const x = c.x(later.t);
    const y = c.y(later.p);
    if (inPlot(x, y, c)) return { x, y, right: false };
    const [x0, y0, x1, y1] = seg;
    return x1 >= x0 ? { x: x1, y: y1, right: true } : { x: x0, y: y0, right: true };
  }
  const r = g as { left: number; right: number; top: number; bottom: number };
  if (r.right < 0 || r.left > c.plotW || r.bottom < 0 || r.top > c.priceH) return null;
  const x = c.x(later.t);
  if (inPlot(x, r.top, c)) return { x, y: r.top, right: false };
  return { x: Math.min(r.right, c.plotW), y: Math.min(Math.max(r.top, 0), c.priceH), right: true };
}

/** The pill's top-left for a label `w` wide at `spot`, inside the plot and out of `avoid` (the legend) when there is room under it. */
export function pillAt(spot: LabelSpot, w: number, plotW: number, priceH: number, avoid: Box | null): { x: number; y: number } {
  const x = Math.min(Math.max(spot.right ? spot.x - w - GAP : spot.x + GAP, 2), Math.max(2, plotW - w - 2));
  let y = Math.min(Math.max(spot.y - LABEL_H - 2, 2), priceH - LABEL_H - 2);
  const hits = avoid && x < avoid.right && x + w > avoid.left && y < avoid.bottom && y + LABEL_H > avoid.top;
  if (hits && avoid.bottom + 2 + LABEL_H <= priceH) y = avoid.bottom + 2;
  return { x, y };
}
