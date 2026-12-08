import { ExtendedLineIcon, RayIcon } from "../../../icons";
import type { DrawingBody } from "../../../backend/types";
import type { ToolDef } from "../registry";
import { trendTool, type TrendGeom } from "./trend";

type Trend = Extract<DrawingBody, { kind: "trend" }>;

/**
 * A trend line that runs on past its second point: the extend flag on that point's side, so a
 * ray drawn leftwards runs left. After that the flags are the trend line's, changed in its style.
 */
export const rayTool: ToolDef<Trend, TrendGeom> = {
  ...trendTool,
  id: "ray",
  labelKey: "tools.ray",
  icon: RayIcon,
  code: "KeyY",

  create(points, c) {
    const body = trendTool.create(points, c);
    const right = body.b.t >= body.a.t;
    return { ...body, extendLeft: !right, extendRight: right };
  },
};

/** A trend line that runs on past both of its points. */
export const extendedTool: ToolDef<Trend, TrendGeom> = {
  ...trendTool,
  id: "extended",
  labelKey: "tools.extended",
  icon: ExtendedLineIcon,
  code: "KeyE",

  create(points, c) {
    return { ...trendTool.create(points, c), extendLeft: true, extendRight: true };
  },
};
