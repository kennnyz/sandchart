import type { FrameInput, Series } from "./render";
import { candleBody } from "./types/candles";
import type { Columns } from "./types/columns";
import { VOLUME_HEIGHT } from "./theme";
import { indexToX } from "./viewport";

/** Where the volume is drawn: over the bottom of the price plot, in a pane of its own, or not at all. */
export type VolumeMode = "overlay" | "pane" | "hidden";

/** Gap over the tallest bar in the volume pane: the top scale label sits there. */
export const VOLUME_PANE_GAP = 10;

/** Compact volume for the pane's axis: `v` in quantity ticks, as 950, 12.5K, 3.4M, 1.2B. */
export function formatVolume(v: number, qtyScale: number): string {
  const x = v / 10 ** qtyScale;
  const a = Math.abs(x);
  const [unit, suffix] = a >= 1e9 ? [1e9, "B"] : a >= 1e6 ? [1e6, "M"] : a >= 1e3 ? [1e3, "K"] : [1, ""];
  const n = x / unit;
  const digits = Math.abs(n) >= 100 ? 0 : Math.abs(n) >= 10 ? 1 : 2;
  return `${Number(n.toFixed(digits))}${suffix}`;
}

/** Volume under the pane row `y` (CSS px of the plot), for the crosshair label; `vMax` fills the pane less its gap. */
export function volumeAt(pane: { top: number; height: number }, vMax: number, y: number): number {
  const h = pane.height - VOLUME_PANE_GAP;
  return h > 0 ? Math.max(0, (vMax * (pane.top + pane.height - y)) / h) : 0;
}

/** Height of the volume over the price plot: 90 px, at most a quarter of the plot, so panes in a low window leave the price room. */
export function overlayVolumeHeight(priceH: number): number {
  return Math.min(VOLUME_HEIGHT, Math.round(priceH * 0.25));
}

/**
 * Volume bars of `s` from the row `bottom` (CSS px) up to `height` CSS px for the largest one
 * on screen: one per bar, or one per pixel column when `cols` is given (bars under 2 px).
 * Returns that largest volume, the pane's scale; 0 when nothing was drawn.
 */
export function drawVolume(
  f: FrameInput,
  s: Series,
  cols: Columns | null,
  bottom: number,
  height: number,
  plotW: number,
  first: number,
  last: number,
  px: number,
): number {
  const { ctx, dpr, view, theme: th } = f;
  let vMax = 0;
  if (cols) {
    for (let k = 0; k < cols.count; k++) if (cols.vol[k]! > vMax) vMax = cols.vol[k]!;
  } else {
    for (let i = first; i <= last; i++) if (s.volume[i]! > vMax) vMax = s.volume[i]!;
  }
  if (vMax <= 0) return 0;
  const base = Math.round(bottom * dpr);
  const vh = height * dpr;
  ctx.globalAlpha = th.volumeOpacity;
  // One colour: one pass over every bar. Two: rising bars, then falling ones (by the real open and close).
  const split = th.volumeUp !== th.volumeDown;
  for (let pass = 0; pass < (split ? 2 : 1); pass++) {
    const up = pass === 0;
    ctx.fillStyle = up ? th.volumeUp : th.volumeDown;
    if (cols) {
      for (let k = 0; k < cols.count; k++) {
        if (split && cols.close[k]! >= cols.open[k]! !== up) continue;
        const h = Math.round((cols.vol[k]! / vMax) * vh);
        if (h > 0) ctx.fillRect(Math.round(cols.x[k]! * dpr), base - h, px, h);
      }
    } else {
      const { bodyW } = candleBody(view.barWidth, dpr, px);
      for (let i = first; i <= last; i++) {
        if (split && s.close[i]! >= s.open[i]! !== up) continue;
        const h = Math.round((s.volume[i]! / vMax) * vh);
        if (h > 0) ctx.fillRect(Math.round(indexToX(view, i, plotW) * dpr - bodyW / 2), base - h, bodyW, h);
      }
    }
  }
  ctx.globalAlpha = 1;
  return vMax;
}
