import { describe, expect, it } from "vitest";
import type { FrameInput, Series } from "../render";
import { PriceScale } from "../scale";
import { dark } from "../theme";
import { chartType, CHART_TYPES } from "./registry";

/** A context that records `fillRect` calls with the fill style in force. */
function rects(): { ctx: CanvasRenderingContext2D; calls: string[] } {
  const calls: string[] = [];
  const state: Record<string, unknown> = {};
  const ctx = new Proxy(state, {
    get(_, key: string) {
      if (key in state) return state[key];
      return (...args: unknown[]) => calls.push(`${key}(${args.join(",")})${key === "fillRect" ? ` ${String(state.fillStyle)}` : ""}`);
    },
    set(_, key: string, value: unknown) {
      state[key] = value;
      return true;
    },
  });
  return { ctx: ctx as unknown as CanvasRenderingContext2D, calls };
}

export function series(rows: [o: number, h: number, l: number, c: number][]): Series {
  const n = rows.length;
  const col = (k: number) => Float64Array.from(rows, (r) => r[k]!);
  return { time: Float64Array.from(rows, (_, i) => i * 3_600_000), open: col(0), high: col(1), low: col(2), close: col(3), volume: new Float64Array(n).fill(1), count: n };
}

function frame(ctx: CanvasRenderingContext2D, s: Series, barWidth: number): FrameInput {
  return {
    ctx,
    dpr: 1,
    width: 172,
    height: 126,
    axisWidth: 72,
    series: s,
    shown: s,
    type: chartType("candles"),
    view: { barWidth, rightIndex: s.count - 1 },
    scale: new PriceScale(0, 100, 100, "linear"),
    priceDecimals: 0,
    tf: "1h",
    historyStart: null,
    theme: dark,
    indicators: null,
  };
}

describe("registry", () => {
  it("gives candles for an unknown id and has one Alt digit per type", () => {
    expect(chartType("renko").id).toBe("candles");
    expect(CHART_TYPES.map((t) => t.code)).toEqual(CHART_TYPES.map((_, i) => `Digit${i + 1}`));
  });
});

describe("bars", () => {
  it("draws the stem, the open to the left and the close to the right in the outline colour", () => {
    const { ctx, calls } = rects();
    // One rising bar centred on the plot's right edge (x 100): body 7 px from 97, stem 1 px at 100.
    const s = series([[40, 80, 20, 60]]);
    chartType("bars").paint(frame(ctx, s, 10), 100, 100, 0, 0, 1);
    const up = dark.upCandle.border;
    expect(calls).toEqual([`fillRect(100,20,1,60) ${up}`, `fillRect(97,60,3,1) ${up}`, `fillRect(101,40,3,1) ${up}`]);
  });

  it("keeps only the stem when the bar is too narrow for ticks", () => {
    const { ctx, calls } = rects();
    const s = series([[60, 80, 20, 40]]);
    chartType("bars").paint(frame(ctx, s, 2), 100, 100, 0, 0, 1);
    expect(calls).toEqual([`fillRect(100,20,1,60) ${dark.downCandle.border}`]);
  });
});

describe("line and area", () => {
  it("draws one stroke through the closes, and the area one fill down to the price plot's bottom first", () => {
    const s = series([
      [0, 0, 0, 10],
      [0, 0, 0, 50],
      [0, 0, 0, 30],
    ]);
    const line = rects();
    chartType("line").paint(frame(line.ctx, s, 10), 100, 80, 0, 2, 1);
    expect(line.calls).toEqual(["beginPath()", "moveTo(80,90)", "lineTo(90,50)", "lineTo(100,70)", "stroke()"]);
    const area = rects();
    chartType("area").paint(frame(area.ctx, s, 10), 100, 80, 0, 2, 1);
    expect(area.calls).toEqual([
      "beginPath()",
      "moveTo(80,90)",
      "lineTo(90,50)",
      "lineTo(100,70)",
      "lineTo(100,80)",
      "lineTo(80,80)",
      "closePath()",
      "fill()",
      "beginPath()",
      "moveTo(80,90)",
      "lineTo(90,50)",
      "lineTo(100,70)",
      "stroke()",
    ]);
  });

  it("reads only the close for autoscale and the magnet", () => {
    expect([chartType("line").extent, chartType("line").snap, chartType("area").extent]).toEqual(["close", "close", "close"]);
  });
});
