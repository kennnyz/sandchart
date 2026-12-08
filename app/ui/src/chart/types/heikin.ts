import type { Series } from "../render";
import type { Derive } from "./registry";

/**
 * Heikin Ashi bars from real candles, as floats in tick units (they only become pixels):
 * close = (O + H + L + C) / 4, open = the mean of the previous bar's open and close (of the
 * first bar's open and close for bar 0), high and low take in the open and close.
 */
export const heikinAshi: Derive = {
  fill(src: Series, out: Series, from: number): void {
    for (let i = from; i < src.count; i++) {
      const o = src.open[i]!;
      const h = src.high[i]!;
      const l = src.low[i]!;
      const c = src.close[i]!;
      const close = (o + h + l + c) / 4;
      const open = i === 0 ? (o + c) / 2 : (out.open[i - 1]! + out.close[i - 1]!) / 2;
      out.time[i] = src.time[i]!;
      out.volume[i] = src.volume[i]!;
      out.open[i] = open;
      out.close[i] = close;
      out.high[i] = Math.max(h, open, close);
      out.low[i] = Math.min(l, open, close);
    }
  },
};
