import type { Series } from "../render";
import { indexToX, type Viewport } from "../viewport";

/** Bars narrower than 2 px, one entry per pixel column of the plot; only the first `count` are valid. */
export interface Columns {
  count: number;
  /** Left edge of the column in CSS px. */
  x: Float64Array;
  /** Open of the first bar and close of the last bar in the column. */
  open: Float64Array;
  close: Float64Array;
  hi: Float64Array;
  lo: Float64Array;
  /** The largest volume of a bar in the column. */
  vol: Float64Array;
}

export function emptyColumns(): Columns {
  const none = new Float64Array(0);
  return { count: 0, x: none, open: none, close: none, hi: none, lo: none, vol: none };
}

/** Grows `c` to hold at least `n` columns. */
function ensure(c: Columns, n: number): void {
  if (c.x.length >= n) return;
  c.x = new Float64Array(n);
  c.open = new Float64Array(n);
  c.close = new Float64Array(n);
  c.hi = new Float64Array(n);
  c.lo = new Float64Array(n);
  c.vol = new Float64Array(n);
}

/** Folds bars `first..last` of `s` into the pixel columns they fall in, into `c` (no allocation once grown). */
export function collectColumns(s: Series, first: number, last: number, view: Viewport, plotW: number, c: Columns): Columns {
  ensure(c, Math.ceil(plotW) + 4);
  let n = -1;
  let col = NaN;
  for (let i = first; i <= last; i++) {
    const x = Math.floor(indexToX(view, i, plotW));
    if (x !== col) {
      col = x;
      n++;
      c.x[n] = x;
      c.lo[n] = s.low[i]!;
      c.hi[n] = s.high[i]!;
      c.open[n] = s.open[i]!;
      c.vol[n] = s.volume[i]!;
    } else {
      if (s.low[i]! < c.lo[n]!) c.lo[n] = s.low[i]!;
      if (s.high[i]! > c.hi[n]!) c.hi[n] = s.high[i]!;
      if (s.volume[i]! > c.vol[n]!) c.vol[n] = s.volume[i]!;
    }
    c.close[n] = s.close[i]!;
  }
  c.count = n + 1;
  return c;
}
