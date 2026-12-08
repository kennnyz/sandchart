import type { FrameInput, Series } from "../render";
import type { CandleStyle } from "../theme";
import { indexToX } from "../viewport";
import type { Columns } from "./columns";

const BODY_RATIO = 0.72;

/** Body and wick widths of a bar slot in device px; the wick sits exactly in the middle of the body. */
export function candleBody(barWidth: number, dpr: number, px: number): { bodyW: number; wickW: number; wickOff: number } {
  const slot = barWidth * dpr;
  let bodyW = Math.max(1, Math.round(slot * BODY_RATIO));
  if (slot >= 3 && bodyW > slot - 1) bodyW = Math.floor(slot - 1);
  const wickW = Math.min(px, bodyW);
  // Same parity as the wick, so the wick sits exactly in the middle.
  if ((bodyW - wickW) % 2 !== 0) bodyW = Math.max(wickW, bodyW - 1);
  return { bodyW, wickW, wickOff: (bodyW - wickW) / 2 };
}

/** One candle per bar of `s`: 1 px wick, body with a 1 px border. */
export function paintCandles(f: FrameInput, s: Series, plotW: number, first: number, last: number, px: number): void {
  const { ctx, dpr, view, scale, theme: th } = f;
  const { bodyW, wickW, wickOff } = candleBody(view.barWidth, dpr, px);
  const left = (i: number) => Math.round(indexToX(view, i, plotW) * dpr - bodyW / 2);
  for (let pass = 0; pass < 2; pass++) {
    const up = pass === 0;
    const style: CandleStyle = up ? th.upCandle : th.downCandle;
    ctx.fillStyle = style.wick;
    for (let i = first; i <= last; i++) {
      if (s.close[i]! >= s.open[i]! !== up) continue;
      const hi = Math.round(scale.toY(s.high[i]!) * dpr);
      const lo = Math.round(scale.toY(s.low[i]!) * dpr);
      ctx.fillRect(left(i) + wickOff, hi, wickW, Math.max(px, lo - hi));
    }
    ctx.fillStyle = style.border;
    for (let i = first; i <= last; i++) {
      if (s.close[i]! >= s.open[i]! !== up) continue;
      const top = Math.round(scale.toY(Math.max(s.open[i]!, s.close[i]!)) * dpr);
      const bottom = Math.round(scale.toY(Math.min(s.open[i]!, s.close[i]!)) * dpr);
      // A body shorter than 1 px is drawn as a 1 px line.
      ctx.fillRect(left(i), top, bodyW, Math.max(px, bottom - top));
    }
    if (bodyW <= 2 * px) continue;
    ctx.fillStyle = style.body;
    for (let i = first; i <= last; i++) {
      if (s.close[i]! >= s.open[i]! !== up) continue;
      const top = Math.round(scale.toY(Math.max(s.open[i]!, s.close[i]!)) * dpr);
      const bottom = Math.round(scale.toY(Math.min(s.open[i]!, s.close[i]!)) * dpr);
      if (bottom - top > 2 * px) ctx.fillRect(left(i) + px, top + px, bodyW - 2 * px, bottom - top - 2 * px);
    }
  }
}

/** Bars narrower than 2 px: one min-max bar per pixel column, in the colour of its direction. */
export function paintColumns(f: FrameInput, c: Columns, px: number): void {
  const { ctx, dpr, scale, theme: th } = f;
  for (let pass = 0; pass < 2; pass++) {
    const up = pass === 0;
    ctx.fillStyle = up ? th.upCandle.border : th.downCandle.border;
    for (let k = 0; k < c.count; k++) {
      if (c.close[k]! >= c.open[k]! !== up) continue;
      const hi = Math.round(scale.toY(c.hi[k]!) * dpr);
      const lo = Math.round(scale.toY(c.lo[k]!) * dpr);
      ctx.fillRect(Math.round(c.x[k]! * dpr), hi, px, Math.max(px, lo - hi));
    }
  }
}
