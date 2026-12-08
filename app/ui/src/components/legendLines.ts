import type { LiveCandle } from "../backend/types";
import { formatChange, formatPrice } from "../chart/format";
import type { LegendLine, LegendPart } from "../chart/snapshot";
import type { ChartTheme } from "../chart/theme";
import { t } from "../i18n";

export type { LegendLine, LegendPart } from "../chart/snapshot";

export function trimZeros(s: string): string {
  return s.includes(".") ? s.replace(/\.?0+$/, "") : s;
}

export interface LegendInput {
  symbol: string;
  /** Timeframe and source, e.g. "1h · Binance". */
  subtitle: string;
  candle: LiveCandle | null;
  /** Close of the bar before `candle`; the change is measured from it (from the open when absent). */
  prevClose: number | null;
  priceScale: number;
  qtyScale: number;
  theme: ChartTheme;
  /** The line of prices is shown (the "Candle prices" setting). */
  prices: boolean;
}

/**
 * The main legend as lines of coloured text: the symbol with the timeframe and source, then
 * O H L C, the change and V of `candle` unless `prices` is off. The legend over the chart and the chart
 * image both draw these.
 */
export function legendLines({ symbol, subtitle, candle, prevClose, priceScale, qtyScale, theme, prices }: LegendInput): LegendLine[] {
  const lines: LegendLine[] = [
    [
      { text: symbol, color: theme.fg, gap: 8, strong: true },
      { text: subtitle, color: theme.muted },
    ],
  ];
  if (!candle || !prices) return lines;
  const pair = (label: string, value: string): LegendPart[] => [
    { text: `${label} `, color: theme.muted },
    { text: value, color: theme.fg, gap: 10 },
  ];
  const base = prevClose ?? candle.open;
  const c = formatChange(candle.close - base, base, priceScale);
  lines.push([
    ...pair(t("legend.open"), formatPrice(candle.open, priceScale)),
    ...pair(t("legend.high"), formatPrice(candle.high, priceScale)),
    ...pair(t("legend.low"), formatPrice(candle.low, priceScale)),
    ...pair(t("legend.close"), formatPrice(candle.close, priceScale)),
    { text: `${c.abs} (${c.pct})`, color: c.dir < 0 ? theme.fall : theme.rise, gap: 10 },
    ...pair(t("legend.volume"), trimZeros(formatPrice(candle.volume, qtyScale))),
  ]);
  return lines;
}
