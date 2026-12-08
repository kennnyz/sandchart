import type { ReactNode } from "react";
import type { LiveCandle } from "../backend/types";
import { MONO_FAMILY, type ChartTheme } from "../chart/theme";
import { legendLines, type LegendPart } from "./legendLines";

export { trimZeros } from "./legendLines";

export interface LegendProps {
  symbol: string;
  /** Timeframe and source, e.g. "1h · Binance". */
  subtitle: string;
  /** Symbol of the candles actually on the chart; empty while the chart is loading. */
  dataSymbol: string;
  candle: LiveCandle | null;
  /** Close of the bar before `candle`; the change is measured from it (from the open when absent). */
  prevClose: number | null;
  priceScale: number;
  qtyScale: number;
  theme: ChartTheme;
  /** The line of prices is shown. */
  prices: boolean;
  /** A line under the values that takes clicks (the Heikin Ashi notice). */
  notice?: ReactNode;
}

function part(p: LegendPart, i: number) {
  const style = p.strong
    ? { color: p.color, fontSize: 15, fontWeight: 600, marginRight: p.gap }
    : { color: p.color, marginRight: p.gap };
  return (
    <span key={i} style={style}>
      {p.text}
    </span>
  );
}

/** Symbol, timeframe and O H L C V of the candle under the crosshair (or the last one). */
export function Legend({ symbol, subtitle, dataSymbol, candle, prevClose, priceScale, qtyScale, theme, prices, notice }: LegendProps) {
  const [head, values] = legendLines({ symbol, subtitle, candle, prevClose, priceScale, qtyScale, theme, prices });
  return (
    <div
      data-testid="legend"
      data-time={candle?.time ?? ""}
      data-symbol={dataSymbol}
      style={{
        position: "absolute",
        zIndex: 1,
        top: 14,
        left: 12,
        pointerEvents: "none",
        fontFamily: MONO_FAMILY,
        fontSize: 12,
        lineHeight: "18px",
        whiteSpace: "nowrap",
        userSelect: "none",
      }}
    >
      <div>{head!.map(part)}</div>
      {values && <div>{values.map(part)}</div>}
      {notice}
    </div>
  );
}
