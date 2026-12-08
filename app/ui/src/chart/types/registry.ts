import { ChartArea, ChartCandlestick, ChartLine } from "lucide-react";
import { BarsIcon, HeikinAshiIcon, type Icon } from "../../icons";
import type { FrameInput, Series } from "../render";
import { paintBars } from "./bars";
import { paintCandles, paintColumns } from "./candles";
import type { Columns } from "./columns";
import { heikinAshi } from "./heikin";
import { paintLine, paintLineDense } from "./line";

export type ChartTypeId = "candles" | "bars" | "line" | "area" | "heikin";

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
  /** Bars of 2 px and wider, from `f.shown`; `priceH` is the height of the price plot. */
  paint(f: FrameInput, plotW: number, priceH: number, first: number, last: number, px: number): void;
  /** Bars under 2 px: the pixel columns of `f.shown`. */
  paintDense(f: FrameInput, cols: Columns, priceH: number, px: number): void;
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
  paint: (f, plotW, _priceH, first, last, px) => paintCandles(f, f.shown, plotW, first, last, px),
  paintDense: (f, cols, _priceH, px) => paintColumns(f, cols, px),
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
  paint: (f, plotW, _priceH, first, last, px) => paintBars(f, plotW, first, last, px),
  // On 1 px a bar and a candle look the same.
  paintDense: (f, cols, _priceH, px) => paintColumns(f, cols, px),
};

/** A line, and an area under it, through the closes: autoscale and the magnet read only the close. */
function lineType(id: "line" | "area", icon: Icon, code: string): ChartTypeDef {
  const area = id === "area";
  return {
    id,
    labelKey: `chartType.${id}`,
    icon,
    code,
    derive: null,
    extent: "close",
    snap: "close",
    synthetic: false,
    paint: paintLine(area),
    paintDense: paintLineDense(area),
  };
}

/** Averaged candles: drawn like candles from a derived series, so the legend names the type. */
const heikin: ChartTypeDef = { ...candles, id: "heikin", labelKey: "chartType.heikin", icon: HeikinAshiIcon, code: "Digit5", derive: heikinAshi, synthetic: true };

export const CHART_TYPES: readonly ChartTypeDef[] = [
  candles,
  bars,
  lineType("line", ChartLine, "Digit3"),
  lineType("area", ChartArea, "Digit4"),
  heikin,
];

/** The type `id`; an unknown id gives candles. */
export function chartType(id: string): ChartTypeDef {
  return CHART_TYPES.find((t) => t.id === id) ?? candles;
}
