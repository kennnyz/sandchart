import { ChannelIcon } from "../../../icons";
import type { Anchor, DrawingBody } from "../../../backend/types";
import { channelOffset, levelAt } from "../../../alertLevel";
import { clipLine, distToLine, lineTouchesBox } from "../geometry";
import type { Point, ToolDef } from "../registry";
import { RECT_FILL_ALPHA } from "./rect";

type Channel = Extract<DrawingBody, { kind: "channel" }>;

/** One line of a channel on screen: its points at the times of a and b, and the visible part. */
interface Edge {
  ax: number;
  ay: number;
  bx: number;
  by: number;
  seg: [number, number, number, number] | null;
}

export interface ChannelGeom {
  base: Edge;
  /** The parallel through c. */
  par: Edge;
  mid: Edge | null;
  /** Whether the lines run on past a, and past b (on screen). */
  extA: boolean;
  extB: boolean;
  path: Path2D | null;
  midPath: Path2D | null;
  fill: Path2D | null;
}

const DASH = [4, 4];

/** Extend flags of the ends: "left" and "right" are on screen, a is left when it is earlier. */
function ends(body: Channel): { extA: boolean; extB: boolean } {
  return body.a.t <= body.b.t
    ? { extA: body.extendLeft, extB: body.extendRight }
    : { extA: body.extendRight, extB: body.extendLeft };
}

/** The offset of the parallel in ticks; 0 while it is placed (c on the base line) or when it does not fit. */
function offset(body: Channel): number {
  return channelOffset(body.a, body.b, body.c) ?? 0;
}

function edge(a: Point, b: Point, extA: boolean, extB: boolean, w: number, h: number): Edge {
  return { ax: a.x, ay: a.y, bx: b.x, by: b.y, seg: clipLine(a.x, a.y, b.x, b.y, extA, extB, w, h) };
}

/** The base line moved to a-b; the parallel keeps its offset (c follows at its own time). */
function withBase(body: Channel, a: Anchor, b: Anchor): Channel {
  if (a.t === b.t) return body;
  const base = levelAt({ kind: "line", a, b, extendLeft: true, extendRight: true }, body.c.t);
  return base === null ? body : { ...body, a, b, c: { t: body.c.t, p: base + offset(body) } };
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
  create(points) {
    const a = points[0]!;
    const b = points[1] ?? a;
    const c = points[2] ?? b;
    return { kind: "channel", a: { ...a }, b: { ...b }, c: { ...c }, extendLeft: false, extendRight: false, mid: true };
  },

  timeSpan(body) {
    const lo = Math.min(body.a.t, body.b.t);
    const hi = Math.max(body.a.t, body.b.t);
    return [body.extendLeft ? -Infinity : lo, body.extendRight ? Infinity : hi];
  },

  layout(body, c) {
    const d = offset(body);
    const { extA, extB } = ends(body);
    const ax = c.x(body.a.t);
    const bx = c.x(body.b.t);
    const at = (x: number, p: number): Point => ({ x, y: c.y(p) });
    const line = (k: number) => edge(at(ax, body.a.p + k), at(bx, body.b.p + k), extA, extB, c.plotW, c.priceH);
    const half = Math.sign(d) * Math.round(Math.abs(d) / 2);
    return {
      base: line(0),
      par: line(d),
      mid: body.mid && d !== 0 ? line(half) : null,
      extA,
      extB,
      path: null,
      midPath: null,
      fill: null,
    };
  },

  paint(ctx, g) {
    if (!g.path) {
      g.path = new Path2D();
      for (const e of [g.base, g.par]) {
        if (!e.seg) continue;
        g.path.moveTo(e.seg[0], e.seg[1]);
        g.path.lineTo(e.seg[2], e.seg[3]);
      }
      if (g.mid?.seg) {
        g.midPath = new Path2D();
        g.midPath.moveTo(g.mid.seg[0], g.mid.seg[1]);
        g.midPath.lineTo(g.mid.seg[2], g.mid.seg[3]);
      }
      // Between the two lines, over the span both cover on screen (far past the plot when extended).
      const far = 1e6;
      const span = (e: Edge, u: number) => ({ x: e.ax + u * (e.bx - e.ax), y: e.ay + u * (e.by - e.ay) });
      const dx = g.base.bx - g.base.ax;
      const u0 = g.extA && dx !== 0 ? -far / Math.abs(dx) : 0;
      const u1 = g.extB && dx !== 0 ? 1 + far / Math.abs(dx) : 1;
      const pts = [span(g.base, u0), span(g.base, u1), span(g.par, u1), span(g.par, u0)];
      g.fill = new Path2D();
      g.fill.moveTo(pts[0]!.x, pts[0]!.y);
      for (const p of pts.slice(1)) g.fill.lineTo(p.x, p.y);
      g.fill.closePath();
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
    const near = (e: Edge) => e.seg !== null && distToLine(x, y, e.ax, e.ay, e.bx, e.by, g.extA, g.extB) <= tol;
    return near(g.base) || near(g.par) || inside(g, x, y);
  },

  touches(g, box) {
    const crosses = (e: Edge) => e.seg !== null && lineTouchesBox(e.ax, e.ay, e.bx, e.by, g.extA, g.extB, box);
    return crosses(g.base) || crosses(g.par) || inside(g, (box.left + box.right) / 2, (box.top + box.bottom) / 2);
  },

  /** a, b, the parallel at a's time and at b's, and the middle of the base (the grip). */
  handles(g) {
    const { base, par } = g;
    return [
      { x: base.ax, y: base.ay },
      { x: base.bx, y: base.by },
      { x: par.ax, y: par.ay },
      { x: par.bx, y: par.by },
      { x: (base.ax + base.bx) / 2, y: (base.ay + base.by) / 2 },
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

/** (x, y) lies between the two lines, within the span they cover. */
function inside(g: ChannelGeom, x: number, y: number): boolean {
  const { base, par } = g;
  const dx = base.bx - base.ax;
  if (dx === 0 || (!base.seg && !par.seg)) return false;
  const u = (x - base.ax) / dx;
  if ((u < 0 && !g.extA) || (u > 1 && !g.extB)) return false;
  const y0 = base.ay + u * (base.by - base.ay);
  const y1 = par.ay + u * (par.by - par.ay);
  return y >= Math.min(y0, y1) && y <= Math.max(y0, y1);
}
