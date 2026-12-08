import { HorizontalRayIcon } from "../../../icons";
import type { DrawingBody } from "../../../backend/types";
import type { ToolDef } from "../registry";

type Hray = Extract<DrawingBody, { kind: "hray" }>;

interface HrayGeom {
  x: number;
  y: number;
  plotW: number;
  path: Path2D | null;
}

/** A level from a point on to the right edge, with its price tagged on the axis. */
export const hrayTool: ToolDef<Hray, HrayGeom> = {
  id: "hray",
  kind: "hray",
  group: "lines",
  labelKey: "tools.hray",
  icon: HorizontalRayIcon,
  code: "KeyJ",
  placement: { clicks: 1 },

  create(points) {
    const a = points[0]!;
    return { kind: "hray", a: { t: a.t, p: a.p } };
  },

  timeSpan(body) {
    return [body.a.t, Infinity];
  },

  layout(body, c) {
    return { x: c.x(body.a.t), y: c.y(body.a.p), plotW: c.plotW, path: null };
  },

  paint(ctx, g, look) {
    if (g.x > g.plotW) return;
    if (!g.path) {
      // On a device pixel row (odd widths on its centre), as a horizontal line.
      const w = Math.round(look.width * look.dpr);
      const y = (Math.round(g.y * look.dpr) + (w % 2 === 1 ? 0.5 : 0)) / look.dpr;
      g.path = new Path2D();
      g.path.moveTo(Math.max(g.x, 0), y);
      g.path.lineTo(g.plotW, y);
    }
    ctx.stroke(g.path);
  },

  hitTest(g, x, y, tol) {
    return x >= g.x - tol && x <= g.plotW && Math.abs(y - g.y) <= tol;
  },

  touches(g, box) {
    return g.y >= box.top && g.y <= box.bottom && box.right >= g.x && box.left <= g.plotW;
  },

  handles(g) {
    return [{ x: g.x, y: g.y }];
  },

  moveBy(body, m) {
    return { kind: "hray", a: m.anchor(body.a) };
  },

  moveHandle(_body, _index, a) {
    return { kind: "hray", a: { t: a.t, p: a.p } };
  },

  axisPrices(body) {
    return [body.a.p];
  },
};
