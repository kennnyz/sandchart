import { ChannelIcon } from "../../../icons";
import type { Anchor, DrawingBody } from "../../../backend/types";
import { channelParallel, levelValue } from "../../../alertLevel";
import { tickLine, tickLineDist, tickLineTouches, tickLineVisible, traceTickLine, type LineLevel, type TickLine } from "../geometry";
import type { ToolDef } from "../registry";
import { RECT_FILL_ALPHA } from "./rect";

type Channel = Extract<DrawingBody, { kind: "channel" }>;

export interface ChannelGeom {
  base: TickLine;
  /** The parallel through c. */
  par: TickLine;
  mid: TickLine | null;
  /** Whether the lines run on past a, and past b (on screen). */
  extA: boolean;
  extB: boolean;
  path: Path2D | null;
  midPath: Path2D | null;
  fill: Path2D | null;
}

const DASH = [4, 4];

/** A line of the channel through `a` and `b`, with its flags and mode. */
function lineOf(body: Channel, a: Anchor, b: Anchor): LineLevel {
  return { kind: "line", a, b, extendLeft: body.extendLeft, extendRight: body.extendRight, log: body.log };
}

/** The parallel's anchors at the times of a and b; the base line's while it is placed (c on the base line) or when it does not fit. */
function parallel(body: Channel): [Anchor, Anchor] {
  return channelParallel(body.a, body.b, body.c, body.log) ?? [body.a, body.b];
}

/** The base line moved to a-b; the parallel keeps its offset, or on a log channel its ratio (c follows at its own time). */
function withBase(body: Channel, a: Anchor, b: Anchor): Channel {
  if (a.t === b.t) return body;
  const along = (x: Anchor, y: Anchor) => levelValue({ ...lineOf(body, x, y), extendLeft: true, extendRight: true }, body.c.t);
  const now = along(body.a, body.b);
  const next = along(a, b);
  if (now === null || next === null) return body;
  const p = Math.round(body.log ? (next * body.c.p) / now : next + body.c.p - now);
  return { ...body, a, b, c: { t: body.c.t, p } };
}

/** Two parallel lines through a-b and c, filled lightly between them, with an optional middle line. */
export const channelTool: ToolDef<Channel, ChannelGeom> = {
  id: "channel",
  kind: "channel",
  group: "lines",
  labelKey: "tools.channel",
  icon: ChannelIcon,
  code: "KeyK",
  placement: { clicks: 3 },

  /** While the second point is placed the parallel lies on the base line. */
  create(points, coords) {
    const a = points[0]!;
    const b = points[1] ?? a;
    const c = points[2] ?? b;
    const log = coords.logScale ? { log: true } : {};
    return { kind: "channel", a: { ...a }, b: { ...b }, c: { ...c }, extendLeft: false, extendRight: false, mid: true, ...log };
  },

  timeSpan(body) {
    const lo = Math.min(body.a.t, body.b.t);
    const hi = Math.max(body.a.t, body.b.t);
    return [body.extendLeft ? -Infinity : lo, body.extendRight ? Infinity : hi];
  },

  layout(body, c) {
    const [pa, pb] = parallel(body);
    const base = tickLine(lineOf(body, body.a, body.b), c);
    const par = tickLine(lineOf(body, pa, pb), c);
    // The middle line: the arithmetic mean of the edges, on a log channel the geometric one.
    const mean = (p: number, q: number) => (body.log ? Math.sqrt(p * q) : (p + q) / 2);
    const flat = pa.p === body.a.p && pb.p === body.b.p;
    const mid = body.mid && !flat ? tickLine(lineOf(body, { t: pa.t, p: mean(body.a.p, pa.p) }, { t: pb.t, p: mean(body.b.p, pb.p) }), c) : null;
    return { base, par, mid, extA: base.extA, extB: base.extB, path: null, midPath: null, fill: null };
  },

  paint(ctx, g) {
    if (!g.path) {
      g.path = new Path2D();
      traceTickLine(g.path, g.base);
      traceTickLine(g.path, g.par);
      if (g.mid && tickLineVisible(g.mid)) {
        g.midPath = new Path2D();
        traceTickLine(g.midPath, g.mid);
      }
      g.fill = band(g);
    }
    const alpha = ctx.globalAlpha;
    ctx.globalAlpha = alpha * RECT_FILL_ALPHA;
    ctx.fill(g.fill!);
    ctx.globalAlpha = alpha;
    ctx.stroke(g.path);
    if (g.midPath) {
      const dash = ctx.getLineDash();
      ctx.setLineDash(DASH);
      ctx.stroke(g.midPath);
      ctx.setLineDash(dash);
    }
  },

  /** On either line, or inside the band between them. */
  hitTest(g, x, y, tol) {
    return tickLineDist(g.base, x, y) <= tol || tickLineDist(g.par, x, y) <= tol || inside(g, x, y);
  },

  touches(g, box) {
    return tickLineTouches(g.base, box) || tickLineTouches(g.par, box) || inside(g, (box.left + box.right) / 2, (box.top + box.bottom) / 2);
  },

  /** a, b, the parallel at a's time and at b's, and the middle of the base (the grip), on the base where it curves. */
  handles(g) {
    const { base, par } = g;
    const x = (base.ax + base.bx) / 2;
    return [
      { x: base.ax, y: base.ay },
      { x: base.bx, y: base.by },
      { x: par.ax, y: par.ay },
      { x: par.bx, y: par.by },
      { x, y: base.seg ? (base.ay + base.by) / 2 : (base.yAt(x) ?? (base.ay + base.by) / 2) },
    ];
  },
  grip: 4,

  moveBy(body, m) {
    return { ...body, a: m.anchor(body.a), b: m.anchor(body.b), c: m.anchor(body.c) };
  },

  /**
   * An end of the base moves it and the parallel keeps its offset; a handle of the parallel
   * changes only the offset: c goes to that end's time at the price under the pointer.
   */
  moveHandle(body, index, a, horizontal) {
    if (index === 0 || index === 1) {
      const other = index === 0 ? body.b : body.a;
      const moved = { t: a.t, p: horizontal ? other.p : a.p };
      return index === 0 ? withBase(body, moved, body.b) : withBase(body, body.a, moved);
    }
    const end = index === 2 ? body.a : body.b;
    const c = { t: end.t, p: a.p };
    return c.p === end.p ? body : { ...body, c };
  },
};

/**
 * The band between the two lines. Straight lines: over the span both cover on screen (far past
 * the plot when extended). Curved: their polylines, one forward and the other back.
 */
function band(g: ChannelGeom): Path2D {
  const fill = new Path2D();
  const { base, par } = g;
  if (base.runs || par.runs) {
    const pts = (l: TickLine) => l.runs?.flat() ?? l.seg ?? [];
    const fwd = pts(base);
    const back = pts(par);
    for (let i = 0; i < fwd.length; i += 2) (i === 0 ? fill.moveTo : fill.lineTo).call(fill, fwd[i]!, fwd[i + 1]!);
    for (let i = back.length - 2; i >= 0; i -= 2) fill.lineTo(back[i]!, back[i + 1]!);
    fill.closePath();
    return fill;
  }
  const far = 1e6;
  const span = (e: TickLine, u: number) => ({ x: e.ax + u * (e.bx - e.ax), y: e.ay + u * (e.by - e.ay) });
  const dx = base.bx - base.ax;
  const u0 = g.extA && dx !== 0 ? -far / Math.abs(dx) : 0;
  const u1 = g.extB && dx !== 0 ? 1 + far / Math.abs(dx) : 1;
  const pts = [span(base, u0), span(base, u1), span(par, u1), span(par, u0)];
  fill.moveTo(pts[0]!.x, pts[0]!.y);
  for (const p of pts.slice(1)) fill.lineTo(p.x, p.y);
  fill.closePath();
  return fill;
}

/** (x, y) lies between the two lines, within the span they cover. */
function inside(g: ChannelGeom, x: number, y: number): boolean {
  const { base, par } = g;
  const dx = base.bx - base.ax;
  if (dx === 0 || (!tickLineVisible(base) && !tickLineVisible(par))) return false;
  const u = (x - base.ax) / dx;
  if ((u < 0 && !g.extA) || (u > 1 && !g.extB)) return false;
  const at = (l: TickLine) => (l.seg ? l.ay + u * (l.by - l.ay) : l.yAt(x));
  const y0 = at(base);
  const y1 = at(par);
  return y0 !== null && y1 !== null && y >= Math.min(y0, y1) && y <= Math.max(y0, y1);
}
