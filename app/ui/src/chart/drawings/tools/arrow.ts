import { MoveUpRight } from "lucide-react";
import type { DrawingBody } from "../../../backend/types";
import { distToLine, lineTouchesBox } from "../geometry";
import type { ToolDef } from "../registry";

type Arrow = Extract<DrawingBody, { kind: "arrow" }>;

/** Length of the head along the arrow, in CSS px, for a line `width` px wide. */
export const headLength = (width: number) => 6 + 2 * width;

interface ArrowGeom {
  ax: number;
  ay: number;
  bx: number;
  by: number;
  /** The head's corners (the tip first), made on the first paint. */
  head: [number, number, number, number, number, number] | null;
  path: Path2D | null;
}

/** Whether (px, py) lies inside the triangle `t`. */
function inTriangle(px: number, py: number, t: NonNullable<ArrowGeom["head"]>): boolean {
  const side = (x0: number, y0: number, x1: number, y1: number) => (x1 - x0) * (py - y0) - (y1 - y0) * (px - x0);
  const d0 = side(t[0], t[1], t[2], t[3]);
  const d1 = side(t[2], t[3], t[4], t[5]);
  const d2 = side(t[4], t[5], t[0], t[1]);
  return (d0 >= 0 && d1 >= 0 && d2 >= 0) || (d0 <= 0 && d1 <= 0 && d2 <= 0);
}

/** A line from `a` with a filled head at `b`. */
export const arrowTool: ToolDef<Arrow, ArrowGeom> = {
  id: "arrow",
  kind: "arrow",
  group: "notes",
  labelKey: "tools.arrow",
  icon: MoveUpRight,
  code: "KeyU",
  placement: { clicks: 2 },

  create(points) {
    const a = points[0]!;
    const b = points[1] ?? a;
    return { kind: "arrow", a: { ...a }, b: { ...b } };
  },

  timeSpan(body) {
    return [Math.min(body.a.t, body.b.t), Math.max(body.a.t, body.b.t)];
  },

  layout(body, c) {
    return { ax: c.x(body.a.t), ay: c.y(body.a.p), bx: c.x(body.b.t), by: c.y(body.b.p), head: null, path: null };
  },

  paint(ctx, g, look) {
    const len = Math.hypot(g.bx - g.ax, g.by - g.ay);
    if (len === 0) return;
    const ux = (g.bx - g.ax) / len;
    const uy = (g.by - g.ay) / len;
    // The head is at most as long as the arrow; the line stops at its base.
    const h = Math.min(headLength(look.width), len);
    const baseX = g.bx - ux * h;
    const baseY = g.by - uy * h;
    const half = h * 0.5;
    if (!g.path) {
      g.head = [g.bx, g.by, baseX - uy * half, baseY + ux * half, baseX + uy * half, baseY - ux * half];
      g.path = new Path2D();
      g.path.moveTo(g.ax, g.ay);
      g.path.lineTo(baseX, baseY);
    }
    ctx.stroke(g.path);
    const t = g.head!;
    ctx.setLineDash([]);
    ctx.fillStyle = look.color;
    ctx.beginPath();
    ctx.moveTo(t[0], t[1]);
    ctx.lineTo(t[2], t[3]);
    ctx.lineTo(t[4], t[5]);
    ctx.closePath();
    ctx.fill();
  },

  hitTest(g, x, y, tol) {
    return distToLine(x, y, g.ax, g.ay, g.bx, g.by, false, false) <= tol || (g.head !== null && inTriangle(x, y, g.head));
  },

  touches(g, box) {
    return lineTouchesBox(g.ax, g.ay, g.bx, g.by, false, false, box);
  },

  /** The tail, the head, then the middle (the grip). */
  handles(g) {
    return [
      { x: g.ax, y: g.ay },
      { x: g.bx, y: g.by },
      { x: (g.ax + g.bx) / 2, y: (g.ay + g.by) / 2 },
    ];
  },
  grip: 2,

  moveBy(body, m) {
    return { kind: "arrow", a: m.anchor(body.a), b: m.anchor(body.b) };
  },

  moveHandle(body, index, a, horizontal) {
    const other = index === 0 ? body.b : body.a;
    const moved = { t: a.t, p: horizontal ? other.p : a.p };
    if (moved.t === other.t && moved.p === other.p) return body;
    return index === 0 ? { ...body, a: moved } : { ...body, b: moved };
  },
};
