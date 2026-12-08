// Known defect: a trend line is drawn straight in pixels between its anchors, while its alert
// follows the line in price over time (`levelAt`, the rule of `Level::at` in Rust). The two
// agree only on a linear price scale, with bars of one length and without a gap between
// them. These tests assert today's drawn prices; a fix that draws what the alert watches
// makes every `drawn` equal to `levelAt` and must change them.

import { describe, expect, it } from "vitest";
import type { DrawingBody } from "../../backend/types";
import { levelAt, watchOf, type Level } from "../../alertLevel";
import { PriceScale } from "../scale";
import { Coords, type Step } from "./geometry";
import { toolFor } from "./registry";
import type { TrendGeom } from "./tools/trend";

const tool = toolFor("trend")!;
const W = 1000;

/** The price the drawn line passes at time `t`, and the level its alert has there. */
function at(body: DrawingBody, c: Coords, t: number): { drawn: number; alert: number | null } {
  const g = tool.layout(body, c) as TrendGeom;
  const y = g.ay + ((g.by - g.ay) * (c.x(t) - g.ax)) / (g.bx - g.ax);
  return { drawn: c.p(y), alert: levelAt((watchOf(body) as { one: Level }).one, t) };
}

function coords(times: number[], step: Step, scale: PriceScale): Coords {
  const time = new Float64Array(times);
  return new Coords(time, time.length, { barWidth: 10, rightIndex: time.length - 1 }, scale, W, 1000, step);
}

const trend = (at0: number, p0: number, at1: number, p1: number): DrawingBody => ({
  kind: "trend",
  a: { t: at0, p: p0 },
  b: { t: at1, p: p1 },
  extendLeft: false,
  extendRight: false,
});

describe("known defect: a trend line and its alert", () => {
  it("part on a log scale: the line passes the geometric mean, the alert waits at the arithmetic one", () => {
    const H = 3_600_000;
    const times = Array.from({ length: 81 }, (_, i) => i * H);
    const c = coords(times, H, new PriceScale(10_000, 200_000, 1000, "log"));
    const got = at(trend(0, 20_000, 80 * H, 100_000), c, 40 * H);
    expect(got.alert).toBe(60_000);
    // sqrt(20 000 * 100 000) = 44 721.36
    expect(got.drawn).toBe(44_721);
  });

  it("part across a gap in the bars: the line crosses it in one bar, the alert counts its time", () => {
    const M5 = 300_000;
    // Ten 5m bars, two hours without bars (24 bars missing), ten more.
    const times = Array.from({ length: 20 }, (_, i) => (i < 10 ? i : i + 24) * M5);
    const c = coords(times, M5, new PriceScale(0, 3000, 1000, "linear"));
    // From the first bar to the last: 19 bars on screen, 43 bar lengths in time.
    const got = at(trend(0, 1000, 43 * M5, 2000 + 150), c, 34 * M5);
    // The first bar after the gap is bar 10 of 19 on screen and 34/43 of the way in time.
    expect(got.drawn).toBe(1000 + Math.round((1150 * 10) / 19)); // 1605
    expect(got.alert).toBe(1000 + Math.round((1150 * 34) / 43)); // 1909
  });

  it("part on 1M: the line counts months, the alert counts days", () => {
    const jan = Date.UTC(2026, 0, 1);
    const feb = Date.UTC(2026, 1, 1);
    const mar = Date.UTC(2026, 2, 1);
    const c = coords([jan, feb, mar], "month", new PriceScale(0, 10_000, 1000, "linear"));
    const got = at(trend(jan, 0, mar, 5900), c, feb);
    // February is one month of two, and 31 days of 59.
    expect(got.drawn).toBe(2950);
    expect(got.alert).toBe(3100);
  });
});
