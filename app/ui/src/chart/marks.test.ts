import { describe, expect, it } from "vitest";
import type { MarkDrawing } from "../backend/types";
import { labelSpot, markBody, MarksLayer, pillAt } from "./marks";

/** A plot 1000 x 500 where a time is its x and a price its y. */
const plot = { x: (t: number) => t, y: (p: number) => p, plotW: 1000, priceH: 500 };
const draw = (shape: MarkDrawing["shape"]): MarkDrawing => ({ id: "d1", shape, label: "x", since: 0 });

describe("the agent's marks on the chart", () => {
  it("paints each shape with a drawing tool's body, never as one of the user's drawings", () => {
    const a = { t: 10, p: 100 };
    const b = { t: 20, p: 200 };
    expect(markBody(draw({ shape: "level", p: 95 }))).toEqual({ kind: "hline", p: 95 });
    expect(markBody(draw({ shape: "trend", a, b, extendRight: true }))).toEqual({ kind: "trend", a, b, extendLeft: false, extendRight: true });
    expect(markBody(draw({ shape: "zone", a, b, extendRight: false }))).toEqual({ kind: "rect", a, b, extendRight: false });
    // Paint only: the layer has nothing that takes a pointer, selects, hit-tests or edits.
    const layer = new MarksLayer() as unknown as Record<string, unknown>;
    for (const m of ["hitTest", "handleAt", "pointerDown", "pointerMove", "pointerUp", "select", "startDrag", "edit"]) {
      expect(layer[m], m).toBeUndefined();
    }
  });

  it("labels a level on its line at the right edge, and nothing when the level is out of view", () => {
    expect(labelSpot(draw({ shape: "level", p: 120 }), null, plot)).toEqual({ x: 1000, y: 120, right: true });
    expect(labelSpot(draw({ shape: "level", p: -5 }), null, plot)).toBeNull();
    expect(labelSpot(draw({ shape: "level", p: 501 }), null, plot)).toBeNull();
  });

  it("labels a trend at its later anchor, at the right end of what shows when that anchor is out of view", () => {
    const trend = draw({ shape: "trend", a: { t: 100, p: 300 }, b: { t: 400, p: 200 }, extendRight: true });
    expect(labelSpot(trend, { seg: [100, 300, 1000, 0] }, plot)).toEqual({ x: 400, y: 200, right: false });
    const off = draw({ shape: "trend", a: { t: 100, p: 300 }, b: { t: 1400, p: 200 }, extendRight: false });
    expect(labelSpot(off, { seg: [100, 300, 1000, 223] }, plot)).toEqual({ x: 1000, y: 223, right: true });
    // Not a pixel of it in view: no label.
    expect(labelSpot(off, { seg: null }, plot)).toBeNull();
  });

  it("labels a zone on its top edge at the later side, at the visible right edge when that is out of view", () => {
    const zone = draw({ shape: "zone", a: { t: 100, p: 300 }, b: { t: 400, p: 200 }, extendRight: false });
    expect(labelSpot(zone, { left: 100, right: 400, top: 200, bottom: 300 }, plot)).toEqual({ x: 400, y: 200, right: false });
    expect(labelSpot(zone, { left: 600, right: 1200, top: -40, bottom: 300 }, plot)).toEqual({ x: 1000, y: 0, right: true });
    expect(labelSpot(zone, { left: 1100, right: 1200, top: 200, bottom: 300 }, plot)).toBeNull();
    expect(labelSpot(zone, { left: 100, right: 400, top: -90, bottom: -10 }, plot)).toBeNull();
  });

  it("keeps a label pill inside the plot and below the legend", () => {
    // Pill 60 wide, 18 tall, 2 px above its point; right-aligned spots end 4 px left of it.
    expect(pillAt({ x: 1000, y: 120, right: true }, 60, 1000, 500, null)).toEqual({ x: 936, y: 100 });
    expect(pillAt({ x: 400, y: 200, right: false }, 60, 1000, 500, null)).toEqual({ x: 404, y: 180 });
    expect(pillAt({ x: 990, y: 5, right: false }, 60, 1000, 500, null)).toEqual({ x: 938, y: 2 });
    const legend = { left: 0, top: 0, right: 500, bottom: 80 };
    expect(pillAt({ x: 200, y: 50, right: false }, 60, 1000, 500, legend)).toEqual({ x: 204, y: 82 });
    // Clear of the legend: where it was.
    expect(pillAt({ x: 700, y: 50, right: false }, 60, 1000, 500, legend)).toEqual({ x: 704, y: 30 });
  });
});
