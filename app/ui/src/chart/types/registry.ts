import { ChartCandlestick } from "lucide-react";
import { BarsIcon, type Icon } from "../../icons";
import type { FrameInput, Series } from "../render";
import { paintBars } from "./bars";
import { paintCandles, paintColumns } from "./candles";
import type { Columns } from "./columns";

export type ChartTypeId = "candles" | "bars";

/**
 * Fills a display series from the real one. Values are floats in tick units and only ever
 * become pixels. `from` is 0 after a load or a prepend, and the last index for a live update.
 */
export interface Derive {
  fill(src: Series, out: Series, from: number): void;
}

/**
 * A chart type: how the bars are drawn (ADR 0014). It changes only the picture: prices, the
 * legend, alerts, the replay and the ruler read the real candles.
 */
export interface ChartTypeDef {
  id: ChartTypeId;
  /** i18n key of its name. */
  labelKey: string;
  icon: Icon;
  /** `KeyboardEvent.code` that picks it with Alt. */
  code: string;
  /** Null: the shown series is the real one. */
  derive: Derive | null;
  /** What autoscale reads: the bars' high and low, or only the close. */
  extent: "bar" | "close";
  /** What the magnet offers: open, high, low and close, or only the close. */
  snap: "ohlc" | "close";
  /** The bars are not real prices: the legend names the type. */
  synthetic: boolean;
  /** Bars of 2 px and wider, from `f.shown`. */
  paint(f: FrameInput, plotW: number, first: number, last: number, px: number): void;
  /** Bars under 2 px: the pixel columns of `f.shown`. */
  paintDense(f: FrameInput, cols: Columns, px: number): void;
}

const candles: ChartTypeDef = {
  id: "candles",
  labelKey: "chartType.candles",
  icon: ChartCandlestick,
  code: "Digit1",
  derive: null,
  extent: "bar",
  snap: "ohlc",
  synthetic: false,
  paint: (f, plotW, first, last, px) => paintCandles(f, f.shown, plotW, first, last, px),
  paintDense: paintColumns,
};

const bars: ChartTypeDef = {
  id: "bars",
  labelKey: "chartType.bars",
  icon: BarsIcon,
  code: "Digit2",
  derive: null,
  extent: "bar",
  snap: "ohlc",
  synthetic: false,
  paint: paintBars,
  // On 1 px a bar and a candle look the same.
  paintDense: paintColumns,
};

export const CHART_TYPES: readonly ChartTypeDef[] = [candles, bars];

/** The type `id`; an unknown id gives candles. */
export function chartType(id: string): ChartTypeDef {
  return CHART_TYPES.find((t) => t.id === id) ?? candles;
}
