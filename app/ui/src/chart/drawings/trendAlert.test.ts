// A sloped line is drawn where its alert watches (ADR 0015): straight when the line's mode
// matches the price scale, with bars of one length and no gap between them, and elsewhere
// along its level. These tests read the line as painted and compare it with `levelAt`.

import { describe, expect, it } from "vitest";
import type { DrawingBody } from "../../backend/types";
import { levelAt, watchOf, type Level } from "../../alertLevel";
import { PriceScale } from "../scale";
import { Coords, type Step } from "./geometry";
import { toolFor } from "./registry";
import type { TrendGeom } from "./tools/trend";

const tool = toolFor("trend")!;
const W = 1000;

/** The painted line's y at `x`: on the straight segment, or on the polyline between its points. */
function paintedY(g: TrendGeom, x: number): number {
  if (g.seg) return g.ay + ((g.by - g.ay) * (x - g.ax)) / (g.bx - g.ax);
  for (const r of g.runs ?? []) {
    for (let i = 2; i < r.length; i += 2) {
      const [x0, y0, x1, y1] = [r[i - 2]!, r[i - 1]!, r[i]!, r[i + 1]!];
      if (x >= x0 && x <= x1) return x1 === x0 ? y0 : y0 + ((y1 - y0) * (x - x0)) / (x1 - x0);
    }
  }
  throw new Error(`nothing painted at x = ${x}`);
}

/** Where the line is painted at time `t`, where its alert's level is, and whether it is straight. */
function at(body: DrawingBody, c: Coords, t: number): { painted: number; alert: number; level: number | null; straight: boolean } {
  const g = tool.layout(body, c) as TrendGeom;
  const level = levelAt((watchOf(body) as { one: Level }).one, t);
  return { painted: paintedY(g, c.x(t)), alert: c.y(level ?? NaN), level, straight: g.seg !== null };
}

function coords(times: number[], step: Step, scale: PriceScale): Coords {
  const time = new Float64Array(times);
  return new Coords(time, time.length, { barWidth: 10, rightIndex: time.length - 1 }, scale, W, 1000, step);
}

const trend = (at0: number, p0: number, at1: number, p1: number, log = false): DrawingBody => ({
  kind: "trend",
  a: { t: at0, p: p0 },
  b: { t: at1, p: p1 },
  extendLeft: false,
  extendRight: false,
  ...(log ? { log } : {}),
});

const H = 3_600_000;
const hours = Array.from({ length: 81 }, (_, i) => i * H);
const logScale = new PriceScale(10_000, 200_000, 1000, "log");
const linearScale = new PriceScale(0, 200_000, 1000, "linear");

describe("a sloped line is painted where its alert watches", () => {
  // Anchors 20 000 and 100 000: halfway a linear line is at 60 000, a log line at sqrt(20 000 * 100 000) = 44 721.
  it.each([
    ["a linear line on a linear scale is straight", false, linearScale, 60_000, true],
    ["a linear line on a log scale is an arc", false, logScale, 60_000, false],
    ["a log line on a log scale is straight", true, logScale, 44_721, true],
    ["a log line on a linear scale is a curve", true, linearScale, 44_721, false],
  ] as const)("%s", (_, log, scale, level, straight) => {
    const got = at(trend(0, 20_000, 80 * H, 100_000, log), coords(hours, H, scale), 40 * H);
    expect(got.level).toBe(level);
    expect(got.straight).toBe(straight);
    expect(Math.abs(got.painted - got.alert)).toBeLessThan(0.5);
  });

  it("bends across a gap in the bars, where the alert counts the gap's time", () => {
    const M5 = 300_000;
    // Ten 5m bars, two hours without bars (24 bars missing), ten more.
    const times = Array.from({ length: 20 }, (_, i) => (i < 10 ? i : i + 24) * M5);
    const c = coords(times, M5, new PriceScale(0, 3000, 1000, "linear"));
    const got = at(trend(0, 1000, 43 * M5, 2000 + 150), c, 34 * M5);
    expect(got.level).toBe(1000 + Math.round((1150 * 34) / 43)); // 1909
    expect(got.straight).toBe(false);
    expect(Math.abs(got.painted - got.alert)).toBeLessThan(0.5);
  });

  it("bends when a gap lies between an anchor off screen and the bars in view", () => {
    const M5 = 300_000;
    const times = Array.from({ length: 20 }, (_, i) => (i < 10 ? i : i + 24) * M5);
    // Only the ten bars after the gap are in view; anchor a is before the gap, off screen.
    const time = new Float64Array(times);
    const c = new Coords(time, time.length, { barWidth: 120, rightIndex: 19 }, new PriceScale(0, 3000, 1000, "linear"), W, 1000, M5);
    expect(c.x(0)).toBeLessThan(0);
    const got = at(trend(0, 1000, 43 * M5, 2000 + 150), c, 38 * M5);
    expect(got.straight).toBe(false);
    expect(Math.abs(got.painted - got.alert)).toBeLessThan(0.5);
  });

  it("bends on 1M, where the alert counts days, not months", () => {
    const jan = Date.UTC(2026, 0, 1);
    const feb = Date.UTC(2026, 1, 1);
    const mar = Date.UTC(2026, 2, 1);
    const c = coords([jan, feb, mar], "month", new PriceScale(0, 10_000, 1000, "linear"));
    const got = at(trend(jan, 0, mar, 5900), c, feb);
    // February is 31 days of 59.
    expect(got.level).toBe(3100);
    expect(got.straight).toBe(false);
    expect(Math.abs(got.painted - got.alert)).toBeLessThan(0.5);
  });

  it("keeps a curve to at most one point per 2 px and puts the grip on the line", () => {
    const c = coords(hours, H, logScale);
    const g = tool.layout(trend(0, 20_000, 80 * H, 100_000), c) as TrendGeom;
    const points = (g.runs ?? []).reduce((n, r) => n + r.length / 2, 0);
    expect(points).toBeLessThanOrEqual(W / 2 + 3);
    const grip = tool.handles(g)[2]!;
    expect(Math.abs(grip.y - paintedY(g, grip.x))).toBeLessThan(0.5);
  });
});
