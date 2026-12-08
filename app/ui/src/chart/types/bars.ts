import type { FrameInput } from "../render";
import { indexToX } from "../viewport";
import { candleBody } from "./candles";

/** One bar per candle in its outline colour: a stem from high to low, the open to the left, the close to the right. */
export function paintBars(f: FrameInput, plotW: number, first: number, last: number, px: number): void {
  const { ctx, dpr, view, scale, theme: th, shown: s } = f;
  const { bodyW, wickW, wickOff } = candleBody(view.barWidth, dpr, px);
  // Ticks as long as half the body without the stem; none when the bar is too narrow.
  const tick = wickOff;
  for (let pass = 0; pass < 2; pass++) {
    const up = pass === 0;
    ctx.fillStyle = up ? th.upCandle.border : th.downCandle.border;
    for (let i = first; i <= last; i++) {
      if (s.close[i]! >= s.open[i]! !== up) continue;
      const stem = Math.round(indexToX(view, i, plotW) * dpr - bodyW / 2) + wickOff;
      const hi = Math.round(scale.toY(s.high[i]!) * dpr);
      const lo = Math.round(scale.toY(s.low[i]!) * dpr);
      ctx.fillRect(stem, hi, wickW, Math.max(px, lo - hi));
      if (tick <= 0) continue;
      ctx.fillRect(stem - tick, Math.round(scale.toY(s.open[i]!) * dpr), tick, px);
      ctx.fillRect(stem + wickW, Math.round(scale.toY(s.close[i]!) * dpr), tick, px);
    }
  }
}
