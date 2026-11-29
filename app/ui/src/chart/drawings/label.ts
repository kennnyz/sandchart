import type { ChartTheme } from "../theme";
import type { Box } from "./registry";

/** Where pills are being recorded (see `recordPills`); null most of the time. */
let recorder: Box[] | null = null;

/**
 * While `into` is set, every pill painted is added to it (CSS px of the plot), so a later layer
 * can keep its own labels clear of them. Pass null to stop.
 */
export function recordPills(into: Box[] | null): void {
  recorder = into;
}

/**
 * An opaque pill in the chart ground behind a drawing's text, so the text stays readable
 * over candles and grid. The caller sets the text colour afterwards.
 */
export function pill(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, theme: ChartTheme): void {
  const r = Math.min(h / 2, w / 2, 4);
  ctx.fillStyle = theme.bg;
  ctx.beginPath();
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
  ctx.fill();
  recorder?.push({ left: x, top: y, right: x + w, bottom: y + h });
}
