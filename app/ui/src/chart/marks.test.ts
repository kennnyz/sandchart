import { describe, expect, it } from "vitest";
import type { MarkDrawing } from "../backend/types";
import { chartDebug, enableChartDebug } from "./debug";
import { Coords } from "./drawings/geometry";
import { clip, labelSpot, markBody, markGeom, MarksLayer, pillAt } from "./marks";
import { PriceScale } from "./scale";
import { dark } from "./theme";

const H = 3_600_000;
const STEP = 4 * H;
const N = 100;
// 100 bars of 4h, 10 px each; bar i at x = 10 i + 10. Prices 0..10 000 over 1000 px.
const times = new Float64Array(Array.from({ length: N }, (_, i) => i * STEP));
const ohlc = {
  open: Array.from({ length: N }, () => 5_000),
  high: Array.from({ length: N }, () => 6_000),
  low: Array.from({ length: N }, () => 4_000),
  close: Array.from({ length: N }, () => 5_000),
};
const coords = () => new Coords(times, N, { barWidth: 10, rightIndex: 99 }, new PriceScale(0, 10_000, 1000, "linear"), 1000, 1000, STEP, 2, ohlc);

class FakePath {
  moveTo() {}
  lineTo() {}
  rect() {}
  arc() {}
  closePath() {}
}
(globalThis as { Path2D?: unknown }).Path2D ??= FakePath;
// The debug hook publishes itself on `window`, which node has not.
(globalThis as { window?: unknown }).window ??= globalThis;
/** A 2D context that accepts every call and does nothing. */
const ctx = new Proxy({} as CanvasRenderingContext2D, {
  get: (_t, key) => (key === "measureText" ? () => ({ width: 40 }) : () => undefined),
  set: () => true,
});

const draw = (shape: MarkDrawing["shape"], since = 50 * STEP, label: string | null = "x", id = "d1"): MarkDrawing => ({ id, shape, label, since });

/** A layer painted once on `coords()`, with no replay labels in the way. */
function painted(drawings: MarkDrawing[], notes: { time: number; text: string }[] = [], focus: number | null = null, hidden = false) {
  enableChartDebug();
  const l = new MarksLayer();
  l.set({ drawings, notes, focus });
  l.setHidden(hidden);
  const c = coords();
  l.paintBase(ctx, c, 1, dark);
  l.paintLabels(ctx, c, 1, dark, []);
  return { l, c };
}

describe("the agent's marks on the chart", () => {
  it("draws a level as a ray from the bar it was drawn at, never across the whole plot", () => {
    const since = 50 * STEP;
    expect(markBody(draw({ shape: "level", p: 95 }, since))).toEqual({
      kind: "trend",
      a: { t: since - 1, p: 95 },
      b: { t: since, p: 95 },
      extendLeft: false,
      extendRight: true,
    });
    const g = markGeom(draw({ shape: "level", p: 5_000 }, since), coords());
    if (g.kind !== "line" || !g.g.seg) throw new Error("a level is a visible line");
    // It starts at bar 49's right end (x about 510) and runs to the right edge.
    expect(g.g.seg[0]).toBeGreaterThan(495);
    expect(g.g.seg[0]).toBeLessThan(511);
    expect(g.g.seg[2]).toBe(1000);
    const a = { t: 10, p: 100 };
    const b = { t: 20, p: 200 };
    expect(markBody(draw({ shape: "trend", a, b, extendRight: true }))).toEqual({ kind: "trend", a, b, extendLeft: false, extendRight: true });
    expect(markBody(draw({ shape: "zone", a, b, extendRight: false }))).toEqual({ kind: "rect", a, b, extendRight: false });
  });

  it("takes no input: nothing to select, drag or edit; hover only says what is there", () => {
    const layer = new MarksLayer() as unknown as Record<string, unknown>;
    for (const m of ["hitTest", "handleAt", "pointerDown", "pointerMove", "pointerUp", "select", "startDrag", "edit"]) {
      expect(layer[m], m).toBeUndefined();
    }
  });

  it("labels a level on its line at the right edge, and nothing when the level is out of view", () => {
    const c = coords();
    const level = draw({ shape: "level", p: 5_000 });
    expect(labelSpot(level, markGeom(level, c), c)).toEqual({ x: 1000, y: 500, right: true });
    const above = draw({ shape: "level", p: 12_000 });
    expect(labelSpot(above, markGeom(above, c), c)).toBeNull();
  });

  it("labels a trend at its later anchor, at the right end of what shows when that anchor is out of view", () => {
    const c = coords();
    const inView = draw({ shape: "trend", a: { t: 10 * STEP, p: 3_000 }, b: { t: 40 * STEP, p: 6_000 }, extendRight: false });
    expect(labelSpot(inView, markGeom(inView, c), c)).toEqual({ x: c.x(40 * STEP), y: c.y(6_000), right: false });
    const offRight = draw({ shape: "trend", a: { t: 10 * STEP, p: 3_000 }, b: { t: 300 * STEP, p: 6_000 }, extendRight: false });
    const spot = labelSpot(offRight, markGeom(offRight, c), c)!;
    expect(spot.right).toBe(true);
    expect(spot.x).toBeCloseTo(1000, 0);
    const gone = draw({ shape: "trend", a: { t: 300 * STEP, p: 3_000 }, b: { t: 400 * STEP, p: 6_000 }, extendRight: false });
    expect(labelSpot(gone, markGeom(gone, c), c)).toBeNull();
  });

  it("labels a zone on its top edge at the later side, at the visible right edge when that is out of view", () => {
    const c = coords();
    const zone = draw({ shape: "zone", a: { t: 10 * STEP, p: 3_000 }, b: { t: 40 * STEP, p: 6_000 }, extendRight: false });
    expect(labelSpot(zone, markGeom(zone, c), c)).toEqual({ x: c.x(40 * STEP), y: c.y(6_000), right: false });
    const wide = draw({ shape: "zone", a: { t: 60 * STEP, p: 3_000 }, b: { t: 300 * STEP, p: 6_000 }, extendRight: false });
    expect(labelSpot(wide, markGeom(wide, c), c)).toEqual({ x: 1000, y: c.y(6_000), right: true });
    const gone = draw({ shape: "zone", a: { t: 300 * STEP, p: 3_000 }, b: { t: 400 * STEP, p: 6_000 }, extendRight: false });
    expect(labelSpot(gone, markGeom(gone, c), c)).toBeNull();
  });

  it("keeps a label pill inside the plot, below the legend, and left of the replay's own labels", () => {
    // Pill 60 wide, 18 tall, 2 px above its point; right-aligned spots end 4 px left of it.
    expect(pillAt({ x: 1000, y: 120, right: true }, 60, 1000, 500, null)).toEqual({ x: 936, y: 100 });
    expect(pillAt({ x: 400, y: 200, right: false }, 60, 1000, 500, null)).toEqual({ x: 404, y: 180 });
    const legend = { left: 0, top: 0, right: 500, bottom: 80 };
    expect(pillAt({ x: 200, y: 50, right: false }, 60, 1000, 500, legend)).toEqual({ x: 204, y: 82 });
    expect(pillAt({ x: 700, y: 50, right: false }, 60, 1000, 500, legend)).toEqual({ x: 704, y: 30 });
    // The "Replay" cut tag and a trade's stop label on the same line: the pill moves left past both.
    const cutTag = { left: 900, top: 95, right: 980, bottom: 113 };
    const stopTag = { left: 800, top: 100, right: 890, bottom: 118 };
    expect(pillAt({ x: 1000, y: 120, right: true }, 60, 1000, 500, null, [cutTag, stopTag])).toEqual({ x: 736, y: 100 });
    // No room left on the line: no pill.
    expect(pillAt({ x: 100, y: 120, right: true }, 60, 1000, 500, null, [{ left: 0, top: 90, right: 120, bottom: 130 }])).toBeNull();
  });

  it("puts its labels left of the pills the replay painted before them", () => {
    enableChartDebug();
    const l = new MarksLayer();
    l.set({ drawings: [draw({ shape: "level", p: 5_000 }, 50 * STEP, "support")], notes: [], focus: null });
    const c = coords();
    l.paintBase(ctx, c, 1, dark);
    // The replay's cut tag, where the level's label would go at the right edge.
    l.paintLabels(ctx, c, 1, dark, [{ left: 900, top: 470, right: 1000, bottom: 490 }]);
    const label = chartDebug()!.marks.labels[0]!;
    expect(label.x + label.w).toBeLessThanOrEqual(900);
  });

  it("tags each level in view on the price axis, and Hide all hides the drawings, not the notes", () => {
    const level = draw({ shape: "level", p: 5_000 });
    const off = draw({ shape: "level", p: 12_000 }, 50 * STEP, "off", "d2");
    const note = { time: 61 * STEP, text: "why" };
    expect(painted([level, off], [note]).l.axisPrices()).toEqual([5_000]);
    const hidden = painted([level, off], [note], null, true).l;
    expect(hidden.axisPrices()).toEqual([]);
    expect(chartDebug()!.marks.drawings).toEqual([]);
    expect(chartDebug()!.marks.notes).toBe(1);
    expect(hidden.hoverAt(700, 500)).toBeNull();
  });

  it("shows every note of a bar on hover, oldest first, and a read-only hint on a drawing", () => {
    const first = { time: 61 * STEP, text: "first" };
    const second = { time: 61 * STEP, text: "second" };
    const level = draw({ shape: "level", p: 5_000 }, 50 * STEP, "support");
    const zone = draw({ shape: "zone", a: { t: 10 * STEP, p: 2_000 }, b: { t: 30 * STEP, p: 3_000 }, extendRight: false }, 50 * STEP, "demand", "d2");
    const { l, c } = painted([level, zone], [first, second]);
    const mk = chartDebug()!.noteMarkers[0]!;
    expect(chartDebug()!.noteMarkers).toHaveLength(1);
    expect(l.hoverAt(mk.x, mk.y)).toEqual({ kind: "notes", x: mk.x, y: mk.y, notes: [first, second] });
    // On the level's line and on the zone's border; not deep inside the zone, not on empty plot.
    expect(l.hoverAt(700, c.y(5_000) + 2)).toEqual({ kind: "drawing", id: "d1", x: 700, y: c.y(5_000) + 2, label: "support" });
    expect(l.hoverAt(c.x(20 * STEP), c.y(3_000))).toMatchObject({ kind: "drawing", label: "demand" });
    expect(l.hoverAt(c.x(20 * STEP), c.y(2_500))).toBeNull();
    expect(l.hoverAt(700, 100)).toBeNull();
    // The level starts at its bar: left of it there is no line to hover.
    expect(l.hoverAt(200, c.y(5_000))).toBeNull();
  });

  it("highlights the picked note's marker", () => {
    const a = { time: 20 * STEP, text: "a" };
    const b = { time: 40 * STEP, text: "b" };
    painted([], [a, b], b.time);
    expect(chartDebug()!.noteMarkers.map((m) => m.focused)).toEqual([false, true]);
  });

  it("cuts a note in the marker tooltip after the given length", () => {
    expect(clip("abc", 5)).toBe("abc");
    expect(clip("abcdef", 5)).toBe("abcd…");
    expect([...clip("é".repeat(700), 600)]).toHaveLength(600);
  });
});
