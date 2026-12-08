import type { FrameInput } from "../render";
import { indexToX } from "../viewport";
import type { Columns } from "./columns";

/** Line width in CSS px. */
const LINE_WIDTH = 1.5;

/**
 * A line through `n` points in device px, and with `area` a fill from it down to the bottom
 * of the price plot under it: one `fill()` and one `stroke()` per frame.
 */
function paintPath(f: FrameInput, n: number, x: (k: number) => number, y: (k: number) => number, priceH: number, area: boolean): void {
  if (n <= 0) return;
  const { ctx, dpr, theme: th } = f;
  const trace = () => {
    ctx.beginPath();
    ctx.moveTo(x(0), y(0));
    for (let k = 1; k < n; k++) ctx.lineTo(x(k), y(k));
  };
  if (area) {
    trace();
    const bottom = Math.round(priceH * dpr);
    ctx.lineTo(x(n - 1), bottom);
    ctx.lineTo(x(0), bottom);
    ctx.closePath();
    ctx.globalAlpha = th.areaOpacity;
    ctx.fillStyle = th.series;
    ctx.fill();
    ctx.globalAlpha = 1;
  }
  trace();
  ctx.lineWidth = LINE_WIDTH * dpr;
  ctx.lineJoin = "round";
  ctx.strokeStyle = th.series;
  ctx.stroke();
}

/** A line through the closes of bars `first..last` (an area under it with `area`). */
export function paintLine(area: boolean) {
  return (f: FrameInput, plotW: number, priceH: number, first: number, last: number): void => {
    const { dpr, view, scale, shown: s } = f;
    paintPath(
      f,
      last - first + 1,
      (k) => indexToX(view, first + k, plotW) * dpr,
      (k) => scale.toY(s.close[first + k]!) * dpr,
      priceH,
      area,
    );
  };
}

/** Bars under 2 px: one point per pixel column, at the close of its last bar. */
export function paintLineDense(area: boolean) {
  return (f: FrameInput, cols: Columns, priceH: number): void => {
    const { dpr, scale } = f;
    paintPath(f, cols.count, (k) => (cols.x[k]! + 0.5) * dpr, (k) => scale.toY(cols.close[k]!) * dpr, priceH, area);
  };
}
