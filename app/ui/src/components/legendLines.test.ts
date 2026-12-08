import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import type { IndicatorInfo, IndicatorInstance, LiveCandle } from "../backend/types";
import { paintLegend, priceRowsTop, type LegendLine } from "../chart/snapshot";
import { dark } from "../chart/theme";
import { setLanguage } from "../i18n";
import type { IndicatorState } from "../state/indicators";
import { indicatorLine } from "./IndicatorLegend";
import { Legend } from "./Legend";
import { legendLines, type LegendInput } from "./legendLines";

const candle: LiveCandle = { time: 0, open: 10_000, high: 10_500, low: 9_900, close: 10_200, volume: 1_500, closed: true };

function input(prices: boolean): LegendInput {
  return { symbol: "BTCUSDT", subtitle: "1h · Mock", candle, prevClose: 10_000, priceScale: 2, qtyScale: 3, theme: dark, prices };
}

const text = (line: LegendLine | undefined) => (line ?? []).map((p) => p.text).join("");

afterEach(() => setLanguage("en"));

describe("legendLines", () => {
  it("gives the title and the line of prices", () => {
    setLanguage("en");
    const lines = legendLines(input(true));
    expect(lines).toHaveLength(2);
    expect(text(lines[0])).toBe("BTCUSDT1h · Mock");
    expect(text(lines[1])).toBe("O 100.00H 105.00L 99.00C 102.00+2.00 (+2.00%)V 1.5");
  });

  it("keeps only the title when candle prices are off", () => {
    const lines = legendLines(input(false));
    expect(lines).toHaveLength(1);
    expect(text(lines[0])).toBe("BTCUSDT1h · Mock");
  });

  it("writes the open and close in full words in Russian", () => {
    setLanguage("ru");
    expect(text(legendLines(input(true))[1])).toBe("Откр 100.00Макс 105.00Мин 99.00Закр 102.00+2.00 (+2.00%)Об 1.5");
  });
});

describe("Legend", () => {
  const props = { ...input(true), dataSymbol: "BTCUSDT" };

  it("draws the line of prices only when it is on", () => {
    setLanguage("en");
    const on = renderToStaticMarkup(createElement(Legend, props));
    const off = renderToStaticMarkup(createElement(Legend, { ...props, prices: false }));
    expect(on).toContain("105.00");
    expect(off).toContain("BTCUSDT");
    expect(off).not.toContain("105.00");
    expect(off).not.toContain("O ");
  });
});

describe("indicatorLine", () => {
  const info: IndicatorInfo = {
    meta: {
      id: "builtin.sma",
      name: "SMA",
      version: "1.0.0",
      description: "",
      params: [],
      series: [{ id: "sma", label: "SMA", kind: "line", pane: "price", color: 0 }],
    },
    builtin: true,
    repaints: false,
  } as IndicatorInfo;
  const state = { info: () => info } as unknown as IndicatorState;
  const inst: IndicatorInstance = { instance: "i1", moduleId: "builtin.sma", params: [], colors: {}, hidden: false };
  const at = new Map([["sma", 101.5]]);

  it("gives the name and the values", () => {
    expect(indicatorLine(state, inst, at, dark, 2, true).map((p) => p.text)).toEqual(["SMA", "101.50"]);
  });

  it("gives the name only when indicator values are off", () => {
    expect(indicatorLine(state, inst, at, dark, 2, false).map((p) => p.text)).toEqual(["SMA"]);
  });
});

describe("paintLegend", () => {
  /** The rows (CSS px) each text is drawn at, by text. */
  function rowsOf(legend: LegendLine[]): Map<string, number> {
    const rows = new Map<string, number>();
    const ctx = {
      font: "",
      fillStyle: "",
      textBaseline: "",
      textAlign: "",
      fillText: (s: string, _x: number, y: number) => rows.set(s, y),
      measureText: (s: string) => ({ width: s.length * 7 }),
    } as unknown as CanvasRenderingContext2D;
    const o = { legend, indicators: new Map([["i1", [{ text: "SMA", color: "#fff" }]]]), volume: null, brand: null, alerts: false };
    paintLegend(ctx, 1, o, [{ instance: "i1", paneTop: null }], null);
    return rows;
  }

  it("puts the indicator rows under the line of prices, and up when it is hidden", () => {
    expect(priceRowsTop(2)).toBe(54);
    expect(priceRowsTop(1)).toBe(36);
    expect(rowsOf(legendLines(input(true))).get("SMA")).toBe(64);
    expect(rowsOf(legendLines(input(false))).get("SMA")).toBe(46);
  });
});
