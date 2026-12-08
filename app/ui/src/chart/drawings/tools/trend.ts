import { TrendLineIcon } from "../../../icons";
import type { DrawingBody } from "../../../backend/types";
import { tickLine, tickLineDist, tickLineTouches, tickLineVisible, traceTickLine, type LineLevel, type TickLine } from "../geometry";
import type { ToolDef } from "../registry";

type Trend = Extract<DrawingBody, { kind: "trend" }>;

/** The line on screen (see `tickLine`), and its path once painted. */
export interface TrendGeom extends TickLine {
  path: Path2D | null;
}

/** The level of a trend line: what its alert watches, and where it is drawn. */
export function trendLevel(body: Trend): LineLevel {
  return { kind: "line", a: body.a, b: body.b, extendLeft: body.extendLeft, extendRight: body.extendRight, log: body.log };
}

/** A segment between two points; extended to a ray or a line by its extend flags. */
export const trendTool: ToolDef<Trend, TrendGeom> = {
  id: "trend",
  kind: "trend",
  group: "lines",
  labelKey: "tools.trend",
  /** A stored line is named by its flags: the ray and the extended line make the same kind. */
  labelKeyOf(body) {
    if (body.extendLeft && body.extendRight) return "tools.extended";
    return body.extendLeft || body.extendRight ? "tools.ray" : "tools.trend";
  },
  icon: TrendLineIcon,
  code: "KeyT",
  placement: { clicks: 2 },

  /** A line drawn on the log scale is straight there: a log line. */
  create(points, c) {
    const a = points[0]!;
    const b = points[1] ?? a;
    return { kind: "trend", a: { ...a }, b: { ...b }, extendLeft: false, extendRight: false, ...(c.logScale ? { log: true } : {}) };
  },

  timeSpan(body) {
    const lo = Math.min(body.a.t, body.b.t);
    const hi = Math.max(body.a.t, body.b.t);
    return [body.extendLeft ? -Infinity : lo, body.extendRight ? Infinity : hi];
  },

  layout(body, c) {
    return { ...tickLine(trendLevel(body), c), path: null };
  },

  paint(ctx, g) {
    if (!tickLineVisible(g)) return;
    if (!g.path) {
      g.path = new Path2D();
      traceTickLine(g.path, g);
    }
    ctx.stroke(g.path);
  },

  hitTest(g, x, y, tol) {
    return tickLineDist(g, x, y) <= tol;
  },

  touches(g, box) {
    return tickLineTouches(g, box);
  },

  /** The ends, then the middle (the grip), on the line where it curves. */
  handles(g) {
    const x = (g.ax + g.bx) / 2;
    return [
      { x: g.ax, y: g.ay },
      { x: g.bx, y: g.by },
      { x, y: g.seg ? (g.ay + g.by) / 2 : (g.yAt(x) ?? (g.ay + g.by) / 2) },
    ];
  },
  grip: 2,

  moveBy(body, m) {
    return { ...body, a: m.anchor(body.a), b: m.anchor(body.b) };
  },

  moveHandle(body, index, a, horizontal) {
    const other = index === 0 ? body.b : body.a;
    const moved = { t: a.t, p: horizontal ? other.p : a.p };
    if (moved.t === other.t && moved.p === other.p) return body;
    return index === 0 ? { ...body, a: moved } : { ...body, b: moved };
  },
};
