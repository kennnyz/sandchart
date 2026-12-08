import { VerticalLineIcon } from "../../../icons";
import type { DrawingBody } from "../../../backend/types";
import type { ToolDef } from "../registry";

type Vline = Extract<DrawingBody, { kind: "vline" }>;

interface VlineGeom {
  x: number;
  priceH: number;
  path: Path2D | null;
}

/** A line across the price plot at one time, with the time tagged on the axis. */
export const vlineTool: ToolDef<Vline, VlineGeom> = {
  id: "vline",
  kind: "vline",
  group: "lines",
  labelKey: "tools.vline",
  icon: VerticalLineIcon,
  code: "KeyI",
  placement: { clicks: 1 },

  /** At the open time of the bar under the click, as a note. */
  create(points, c) {
    return { kind: "vline", t: c.timeAt(Math.round(c.index(points[0]!.t))) };
  },

  timeSpan(body) {
    return [body.t, body.t];
  },

  layout(body, c) {
    return { x: c.x(body.t), priceH: c.priceH, path: null };
  },

  paint(ctx, g, look) {
    if (!g.path) {
      // On a device pixel column (odd widths on its centre), so the line stays sharp.
      const w = Math.round(look.width * look.dpr);
      const x = (Math.round(g.x * look.dpr) + (w % 2 === 1 ? 0.5 : 0)) / look.dpr;
      g.path = new Path2D();
      g.path.moveTo(x, 0);
      g.path.lineTo(x, g.priceH);
    }
    ctx.stroke(g.path);
  },

  hitTest(g, x, y, tol) {
    return y >= 0 && y <= g.priceH && Math.abs(x - g.x) <= tol;
  },

  touches(g, box) {
    return g.x >= box.left && g.x <= box.right && box.bottom >= 0 && box.top <= g.priceH;
  },

  /** In the middle of its height. */
  handles(g) {
    return [{ x: g.x, y: g.priceH / 2 }];
  },

  moveBy(body, m) {
    return { kind: "vline", t: m.anchor({ t: body.t, p: 1 }).t };
  },

  moveHandle(_body, _index, a) {
    return { kind: "vline", t: a.t };
  },

  axisTimes(body) {
    return [body.t];
  },
};
