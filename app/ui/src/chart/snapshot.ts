import { MONO_FAMILY, type ChartTheme } from "./theme";

// What an image of the chart adds to the base layer: the legend as text on the canvas and
// the brand strip under the chart. Sizes are CSS px; `k` is the image's pixels per CSS px.

/** A run of legend text in one colour; `gap` CSS px follow it, `strong` is the symbol. */
export interface LegendPart {
  text: string;
  color: string;
  gap?: number;
  strong?: boolean;
}

export type LegendLine = LegendPart[];

export interface SnapshotOptions {
  /** The main legend: the symbol line, then the values of the last bar unless they are hidden. */
  legend: LegendLine[];
  /** A row per indicator instance, by instance id: drawn on the price plot or at the top of its pane. */
  indicators: Map<string, LegendLine>;
  /** The row of the volume pane, when the volume has one. */
  volume: LegendLine | null;
  /** The strip under the chart (the right side names the pair, timeframe, source and time), or none. */
  brand: { right: string } | null;
  /** Alert levels and their tags and bells are drawn too. */
  alerts: boolean;
}

/** Height of the brand strip under the chart. */
export const BRAND_HEIGHT = 28;
/** An image has at most this many pixels: past it the scale goes down. */
export const MAX_SNAPSHOT_PIXELS = 16_000_000;
/** The fonts an image draws with; the canvas silently falls back to a system font until they are loaded. */
export const SNAPSHOT_FONTS = [`12px ${MONO_FAMILY}`, `600 15px ${MONO_FAMILY}`, '600 13px "Space Grotesk"'];

/** The legend lines start where the legend over the chart does. */
const LEGEND_LEFT = 12;
const LEGEND_TOP = 14;
const LINE_HEIGHT = 18;
/** Indicator rows: under the main legend on the price plot, and inset at the top of a pane. */
const ROW_HEIGHT = 20;
const PANE_ROWS_INSET = 4;

/** Top of the indicator rows on the price plot, under `lines` lines of the main legend. */
export function priceRowsTop(lines: number): number {
  return LEGEND_TOP + LINE_HEIGHT * lines + 4;
}

/** Pixels per CSS px of an image `w` × `h` CSS px: at least 2, less when it would pass the cap. */
export function snapshotScale(w: number, h: number, dpr: number): number {
  const k = Math.max(2, dpr);
  return w * h * k * k > MAX_SNAPSHOT_PIXELS ? Math.sqrt(MAX_SNAPSHOT_PIXELS / (w * h)) : k;
}

/** One line of legend text with its middle at row `y`. */
export function paintLine(ctx: CanvasRenderingContext2D, k: number, line: LegendLine, x: number, y: number): void {
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  let at = x;
  for (const p of line) {
    ctx.font = p.strong ? `600 ${15 * k}px ${MONO_FAMILY}` : `${12 * k}px ${MONO_FAMILY}`;
    ctx.fillStyle = p.color;
    ctx.fillText(p.text, at * k, Math.round(y * k));
    at += ctx.measureText(p.text).width / k + (p.gap ?? 0);
  }
}

/**
 * The legend as the chart shows it, without a pointer: the main lines, the rows of the
 * indicators on the price plot under them, and a row at the top of each pane.
 */
export function paintLegend(
  ctx: CanvasRenderingContext2D,
  k: number,
  o: SnapshotOptions,
  rows: { instance: string; paneTop: number | null }[],
  volumeTop: number | null,
): void {
  o.legend.forEach((line, i) => paintLine(ctx, k, line, LEGEND_LEFT, LEGEND_TOP + LINE_HEIGHT * (i + 0.5)));
  let priceRow = 0;
  for (const { instance, paneTop } of rows) {
    const line = o.indicators.get(instance);
    if (!line) continue;
    const top = paneTop === null ? priceRowsTop(o.legend.length) + ROW_HEIGHT * priceRow++ : paneTop + PANE_ROWS_INSET;
    paintLine(ctx, k, line, LEGEND_LEFT, top + ROW_HEIGHT / 2);
  }
  if (o.volume && volumeTop !== null) paintLine(ctx, k, o.volume, LEGEND_LEFT, volumeTop + PANE_ROWS_INSET + ROW_HEIGHT / 2);
}

/** The brand mark of the top bar (viewBox 0 0 342 350). */
const MARK = [
  [140, 0, 342, 0, 289, 140, 87, 140],
  [87, 140, 254, 210, 131, 210],
  [53, 210, 254, 210, 201, 350, 0, 350],
];

/** The strip under a chart `w` CSS px wide whose top is at row `top`: the mark and the name on the left, `right` on the right. */
export function paintBrand(ctx: CanvasRenderingContext2D, k: number, th: ChartTheme, w: number, top: number, right: string): void {
  const y0 = Math.round(top * k);
  ctx.fillStyle = th.panel;
  ctx.fillRect(0, y0, Math.round(w * k), Math.round(BRAND_HEIGHT * k));
  ctx.fillStyle = th.line;
  ctx.fillRect(0, y0, Math.round(w * k), Math.max(1, Math.round(k)));
  const mid = top + BRAND_HEIGHT / 2;
  // The mark 14 px high, as in the top bar but smaller.
  const s = (14 / 350) * k;
  ctx.fillStyle = th.fg;
  ctx.beginPath();
  for (const poly of MARK) {
    for (let i = 0; i < poly.length; i += 2) {
      const x = 12 * k + poly[i]! * s;
      const y = (mid - 7) * k + poly[i + 1]! * s;
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    }
    ctx.closePath();
  }
  ctx.fill();
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.font = `600 ${13 * k}px "Space Grotesk", sans-serif`;
  ctx.fillText("Sandchart", 32 * k, Math.round(mid * k));
  ctx.font = `${11 * k}px ${MONO_FAMILY}`;
  ctx.fillStyle = th.muted;
  ctx.textAlign = "right";
  ctx.fillText(right, (w - 12) * k, Math.round(mid * k));
}
