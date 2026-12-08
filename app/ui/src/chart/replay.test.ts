import { describe, expect, it } from "vitest";
import type { ReplayPendingOrder, ReplayPosition, ReplayTrade } from "../backend/types";
import { formatPrice } from "./format";
import {
  clampLevel,
  drawingCut,
  formatR,
  hitLines,
  layoutLines,
  ReplayLayer,
  replayLines,
  snapStart,
  type LineText,
  type ReplayMarks,
} from "./replay";

const trade = (entryBar: number, reason: ReplayTrade["reason"] = "open"): ReplayTrade => ({
  side: "long",
  entryTime: entryBar * 1000,
  entryFillTime: (entryBar + 1) * 1000,
  entryPrice: 100,
  initialStop: 90,
  stop: 90,
  take: 120,
  exitTime: reason === "open" ? null : (entryBar + 2) * 1000,
  exitFillTime: reason === "open" ? null : (entryBar + 3) * 1000,
  exitPrice: reason === "open" ? null : 90,
  reason,
  ambiguous: false,
  qty: 1,
  fills: [],
  risk: 10,
  pnl: reason === "open" ? 170 : -10,
  fees: 0,
  r: reason === "open" ? 0.1 : -1,
});
const text: LineText = {
  qty: (q) => formatPrice(q, 3),
  money: (m) => `${m > 0 ? "+" : m < 0 ? "−" : ""}${formatPrice(Math.abs(m), 2)} USDT`,
  order: (side) => (side === "buy" ? "Buy limit" : "Sell limit"),
  stop: "Stop",
  take: "Take",
};
/** The position of `trade(entryBar)`: long 0.013 from 100, stop 90, take 120, 1R 10.00, marked +1.70. */
const position = (take: number | null = 120): ReplayPosition => ({
  side: "long",
  qty: 13,
  avgEntry: 100,
  stop: 90,
  take,
  risk: 1000,
  unrealized: 170,
});
const limit = (id: number, price: number): ReplayPendingOrder => ({ id, side: "buy", qty: 5, price, stop: null, take: null, placed: 0 });
const marks = (trades: ReplayTrade[], time: number): ReplayMarks => {
  const open = trades.some((t) => t.reason === "open");
  return { trades, time, close: 101, cut: time + 1000, label: "Replay", position: open ? position() : null, orders: [], text };
};
/** Every label 7 px a character. */
const measure = (s: string) => s.length * 7;

describe("replay on the chart", () => {
  it("hides drawings from the cut on until the replay catches up, then shows them all", () => {
    const m = marks([], 5000);
    expect(drawingCut(m)).toBe(6000);
    // Caught up: the chart shows live data again, so nothing after the cut is a secret.
    expect(drawingCut({ ...m, caughtUp: true })).toBeNull();
    expect(drawingCut(null)).toBeNull();
  });

  it("snaps a picked date to the first bar opening at or after it", () => {
    const times = [10, 20, 30, 40];
    expect(snapStart(times, 4, 5)).toBe(10);
    expect(snapStart(times, 4, 20)).toBe(20);
    expect(snapStart(times, 4, 21)).toBe(30);
    expect(snapStart(times, 4, 41)).toBeNull();
    expect(snapStart(times, 2, 25)).toBeNull();
    expect(snapStart([], 0, 1)).toBeNull();
  });

  it("formats R with a sign and one decimal", () => {
    expect(formatR(2)).toBe("+2.0R");
    expect(formatR(-1)).toBe("−1.0R");
    expect(formatR(0)).toBe("0.0R");
    expect(formatR(-0.01)).toBe("0.0R");
    expect(formatR(0.44)).toBe("+0.4R");
  });

  it("keeps a dragged level on its side of the close", () => {
    expect(clampLevel("long", "stop", 100, 150)).toBe(99);
    expect(clampLevel("long", "take", 100, 50)).toBe(101);
    expect(clampLevel("short", "stop", 100, 50)).toBe(101);
    expect(clampLevel("short", "take", 100, 150)).toBe(99);
    expect(clampLevel("long", "stop", 100, 80)).toBe(80);
  });

  it("labels the position with its size, P&L and the open trade's R, its stop and take, and each pending limit", () => {
    const m: ReplayMarks = { ...marks([trade(5)], 6000), orders: [limit(3, 95)] };
    expect(replayLines(m)).toEqual([
      { kind: "position", id: 0, price: 100, parts: ["0.013", "+1.70 USDT · +0.1R"], x: true, drag: false },
      { kind: "stop", id: 0, price: 90, parts: ["Stop"], x: false, drag: true },
      { kind: "take", id: 0, price: 120, parts: ["Take"], x: true, drag: true },
      { kind: "order", id: 3, price: 95, parts: ["Buy limit 0.005"], x: true, drag: true },
    ]);
    // Watching an agent, or past real time: the lines without a × or a drag.
    for (const ro of [{ readOnly: true }, { caughtUp: true }]) {
      expect(replayLines({ ...m, ...ro }).every((l) => !l.x && !l.drag)).toBe(true);
    }
    // The engine's numbers only: the open trade's net P&L and R, the same as the table shows, not the position's gross mark.
    const lost = replayLines({ ...m, trades: [{ ...trade(5), r: -0.31, pnl: -259 }], position: { ...position(), unrealized: -121 } })[0]!;
    expect(lost.parts[1]).toBe("−2.59 USDT · −0.3R");
  });

  it("draws a position without a take: its entry and stop, in autoscale, and the entry line drags a take out", () => {
    const l = new ReplayLayer();
    l.set({ ...marks([{ ...trade(5), take: null }], 6000), position: position(null) });
    const lines = replayLines({ ...marks([trade(5)], 6000), position: position(null) });
    expect(lines.map((x) => x.kind)).toEqual(["position", "stop"]);
    expect(lines[0]!.drag).toBe(true);
    expect(l.scalePrices()).toEqual([100, 90]);
    expect(l.lines().map((x) => [x.kind, x.price])).toEqual([
      ["position", 100],
      ["stop", 90],
    ]);
    // Dragged from the entry line: a new take, kept above the close (101).
    l.startDrag(l.lines()[0]!);
    l.moveDrag(80);
    expect(l.lines().map((x) => [x.kind, x.price])).toEqual([
      ["position", 100],
      ["stop", 90],
      ["take", 102],
    ]);
    l.moveDrag(130);
    expect(l.endDrag()).toEqual({ kind: "protect", take: 130 });
    expect(l.dragging).toBe(false);
  });

  it("puts the labels at the right edge (left of the \"+\"), side by side when they would overlap, and finds the × and the line", () => {
    const m: ReplayMarks = { ...marks([trade(5)], 6000), orders: [limit(3, 95)] };
    const lines = replayLines(m);
    // 10 px a tick: the order line (95) is 50 px under the position line (100), the stop 50 under that.
    const y = (p: number) => 1000 - p * 10;
    const boxes = layoutLines(lines, y, 800, measure);
    const pos = boxes[0]!;
    expect(pos.right).toBe(800 - 22);
    // The take, 200 px away, sits at the edge too; the order (50 px from the stop) as well.
    expect(boxes[2]!.right).toBe(800 - 22);
    expect(boxes[3]!.right).toBe(800 - 22);
    // Two lines a few px apart: the second label moves left of the first.
    const close = layoutLines([lines[0]!, { ...lines[3]!, price: 99.5 }], y, 800, measure);
    expect(close[1]!.right).toBeLessThan(close[0]!.left);

    const order = boxes[3]!;
    // The ×: at the label's right end.
    expect(hitLines(boxes, order.right - 3, order.y)).toEqual({ line: lines[3], on: "x" });
    expect(hitLines(boxes, pos.right - 3, pos.y + 2)).toEqual({ line: lines[0], on: "x" });
    // The stop has no ×; its label and its line anywhere drag it.
    expect(hitLines(boxes, boxes[1]!.right - 3, boxes[1]!.y)).toEqual({ line: lines[1], on: "line" });
    expect(hitLines(boxes, 100, y(90) + 3)).toEqual({ line: lines[1], on: "line" });
    // A label that would sit on the legend goes below it; its line stays and is still grabbed there.
    const legend = { left: 0, top: 0, right: 800, bottom: 30 };
    const top = layoutLines([lines[2]!], () => 5, 800, measure, legend, 500)[0]!;
    expect(top.y).toBe(30 + 2 + 9);
    expect(top.lineY).toBe(5);
    expect(hitLines([top], 100, 6)).toEqual({ line: lines[2], on: "line" });
    // No room below it: it stays on its line.
    expect(layoutLines([lines[2]!], () => 5, 800, measure, legend, 40)[0]!.y).toBe(5);
    // Off every line, and on the position line (it does not drag while there is a take).
    expect(hitLines(boxes, 100, y(97))).toBeNull();
    expect(hitLines(boxes, 100, y(100))).toBeNull();
  });

  it("turns a × into its command and a drag into a protect or a modify", () => {
    const l = new ReplayLayer();
    l.set({ ...marks([trade(5)], 6000), orders: [limit(3, 95)] });
    const [pos, stop, take, order] = l.lines();
    expect(l.press(pos!)).toEqual({ kind: "close" });
    expect(l.press(take!)).toEqual({ kind: "protect", take: null });
    expect(l.press(order!)).toEqual({ kind: "cancel", id: 3 });
    l.startDrag(order!);
    l.moveDrag(97);
    expect(l.lines()[3]!.price).toBe(97);
    expect(l.endDrag()).toEqual({ kind: "modify", id: 3, price: 97 });
    // A stop dragged above the close stays under it.
    l.startDrag(stop!);
    l.moveDrag(150);
    expect(l.endDrag()).toEqual({ kind: "protect", stop: 100 });
    // A press without a move sends nothing.
    l.startDrag(take!);
    expect(l.endDrag()).toBeNull();
    // Tags on the price axis: the lines as drawn.
    expect(l.axisPrices()).toEqual([100, 90, 120, 95]);
  });

  it("keeps a dropped level and its × where it was dropped until the engine answers", () => {
    const l = new ReplayLayer();
    const before = { ...marks([trade(5)], 6000), orders: [limit(3, 95)] };
    l.set(before);
    l.startDrag(l.lines()[3]!);
    l.moveDrag(97);
    expect(l.endDrag()).toEqual({ kind: "modify", id: 3, price: 97 });
    // Not a drag any more, but drawn at the dropped price, also through marks that still show the old one.
    expect(l.dragging).toBe(false);
    expect(l.lines()[3]!.price).toBe(97);
    l.set({ ...before });
    expect(l.lines()[3]!.price).toBe(97);
    // Taken: the next marks are the answer, whatever price they show.
    expect(l.settle(true)).toBe(false);
    l.set({ ...before, orders: [limit(3, 96)] });
    expect(l.lines()[3]!.price).toBe(96);

    // Refused: back at once.
    l.startDrag(l.lines()[3]!);
    l.moveDrag(99);
    l.endDrag();
    expect(l.settle(false)).toBe(true);
    expect(l.lines()[3]!.price).toBe(96);

    // An answer that came before the command finished is shown as it is.
    l.startDrag(l.lines()[3]!);
    l.moveDrag(99);
    l.endDrag();
    l.set({ ...before, orders: [limit(3, 98)] });
    expect(l.lines()[3]!.price).toBe(99);
    expect(l.settle(true)).toBe(true);
    expect(l.lines()[3]!.price).toBe(98);

    // Marks that show the dropped price end the hold; so does the order going away.
    l.startDrag(l.lines()[3]!);
    l.moveDrag(91);
    l.endDrag();
    l.set({ ...before, orders: [limit(3, 91)] });
    expect(l.settle(true)).toBe(false);
    l.set({ ...before, orders: [limit(3, 92)] });
    expect(l.lines()[3]!.price).toBe(92);
    l.startDrag(l.lines()[3]!);
    l.moveDrag(93);
    l.endDrag();
    l.set({ ...before, orders: [] });
    expect(l.lines().map((x) => x.kind)).toEqual(["position", "stop", "take"]);
  });

  it("keeps a drag through new bars while its trade or order lasts, and drops it once gone", () => {
    const l = new ReplayLayer();
    l.set(marks([trade(5)], 5000));
    l.startDrag(l.lines()[1]!);
    l.moveDrag(80);
    expect(l.dragging).toBe(true);
    // Play reveals bars: the same trade, still open, marked to a new close.
    l.set(marks([{ ...trade(5), r: 0.3 }], 6000));
    expect(l.dragging).toBe(true);
    // A close that fell under the dragged stop pushes it back under the close.
    l.set({ ...marks([trade(5)], 6500), close: 79 });
    expect(l.lines()[1]!.price).toBe(78);
    // The trade was stopped: the drag goes with it.
    l.set(marks([trade(5, "stop")], 7000));
    expect(l.dragging).toBe(false);
    // Nor does a drag survive into another trade opened later.
    l.set(marks([trade(5, "stop"), trade(8)], 8000));
    l.startDrag(l.lines()[2]!);
    l.set(marks([trade(5, "stop"), trade(8, "stop"), trade(10)], 10_000));
    expect(l.dragging).toBe(false);
    // An order's drag ends when the order filled or was cancelled.
    l.set({ ...marks([trade(10)], 10_000), orders: [limit(4, 95)] });
    l.startDrag(l.lines()[3]!);
    l.set({ ...marks([trade(10)], 11_000), orders: [limit(4, 95)] });
    expect(l.dragging).toBe(true);
    l.set(marks([trade(10)], 12_000));
    expect(l.dragging).toBe(false);
    l.startDrag(l.lines()[1]!);
    l.set(null);
    expect(l.dragging).toBe(false);
  });
});
