import { describe, expect, it } from "vitest";
import type { Anchor, DrawingBody } from "../../backend/types";
import { PriceScale } from "../scale";
import { Coords } from "./geometry";
import { FIB_LEVELS, fibPrice } from "./tools/fib";
import { MAX_BRUSH_POINTS } from "./tools/brush";
import type { ChannelGeom } from "./tools/channel";
import { clampLabelText, TEXT_MAX_CHARS, TEXT_MAX_WIDTH, wrapText } from "./tools/text";
import { mover as screenMover } from "./layer";
import { TOOL_GROUPS, TOOLS, drawingLabelKey, toolById, toolFor, toolsOf, type Mover } from "./registry";

const H = 3_600_000;
const times = new Float64Array(Array.from({ length: 100 }, (_, i) => i * H));
// 100 hourly bars, 10 px each, the last at x = 1000; prices 0..1000 ticks over 1000 px.
const c = new Coords(times, 100, { barWidth: 10, rightIndex: 99 }, new PriceScale(0, 1000, 1000, "linear"), 1000, 1000, H);
const at = (x: number, y: number): Anchor => ({ t: c.t(x), p: c.p(y) });

/** Moves by (dx, dy) px, as the chart's body drag does. */
const mover = (dx: number, dy: number): Mover => ({
  anchor: (a) => ({ t: c.t(c.x(a.t) + dx), p: c.p(c.y(a.p) + dy) }),
  price: (p) => c.p(c.y(p) + dy),
});

describe("registry", () => {
  it("lists the tools with distinct shortcuts and i18n keys", () => {
    expect(TOOLS.map((t) => t.id)).toEqual(["trend", "ray", "extended", "hline", "hray", "vline", "channel", "fib", "rect", "long", "short", "text", "arrow", "note", "brush"]);
    expect(new Set(TOOLS.map((t) => t.id)).size).toBe(TOOLS.length);
    expect(new Set(TOOLS.map((t) => t.labelKey)).size).toBe(TOOLS.length);
    expect(new Set(TOOLS.map((t) => t.code)).size).toBe(TOOLS.length);
    expect(toolFor("trend")?.code).toBe("KeyT");
    expect(toolFor("hline")?.code).toBe("KeyH");
    expect(TOOLS.map((t) => t.code)).toEqual(["KeyT", "KeyY", "KeyE", "KeyH", "KeyJ", "KeyI", "KeyK", "KeyF", "KeyB", "KeyL", "KeyS", "KeyX", "KeyU", "KeyN", "KeyP"]);
    // Only the brush stays picked after a placement.
    expect(TOOLS.filter((t) => t.sticky).map((t) => t.kind)).toEqual(["brush"]);
  });

  it("puts every tool in a group, in rail order", () => {
    expect(TOOL_GROUPS.flatMap((g) => toolsOf(g).map((t) => t.id))).toEqual(TOOLS.map((t) => t.id));
    expect(toolsOf("lines").map((t) => t.id)).toEqual(["trend", "ray", "extended", "hline", "hray", "vline", "channel"]);
    expect(toolsOf("positions").map((t) => t.id)).toEqual(["long", "short"]);
    expect(toolsOf("studies")).toEqual([]);
  });

  it("names a stored drawing by its tool, and nothing for an unknown kind", () => {
    expect(drawingLabelKey({ kind: "hline", p: 1 })).toBe("tools.hline");
    expect(drawingLabelKey({ kind: "spiral" } as unknown as DrawingBody)).toBeNull();
  });
});

describe("ray and extended line", () => {
  const ray = toolById("ray")!;
  const extended = toolById("extended")!;

  it("make a trend body: a ray extends on the side of its second point", () => {
    expect(ray.kind).toBe("trend");
    expect(ray.create([at(100, 500), at(300, 400)], c)).toMatchObject({ kind: "trend", extendLeft: false, extendRight: true });
    // Drawn leftwards, it runs left.
    expect(ray.create([at(300, 500), at(100, 400)], c)).toMatchObject({ kind: "trend", extendLeft: true, extendRight: false });
    expect(extended.create([at(300, 500), at(100, 400)], c)).toMatchObject({ kind: "trend", extendLeft: true, extendRight: true });
  });

  it("are painted by the trend tool and named by their flags", () => {
    expect(toolFor("trend")!.id).toBe("trend");
    const body = ray.create([at(300, 500), at(100, 400)], c) as Extract<DrawingBody, { kind: "trend" }>;
    expect(drawingLabelKey(body)).toBe("tools.ray");
    expect(drawingLabelKey({ ...body, extendRight: true })).toBe("tools.extended");
    expect(drawingLabelKey({ ...body, extendLeft: false })).toBe("tools.trend");
    // The ray reaches the left edge of the plot.
    const g = toolFor("trend")!.layout(body, c) as { seg: number[] };
    expect(Math.min(g.seg[0]!, g.seg[2]!)).toBe(0);
  });
});

describe("hray", () => {
  const tool = toolFor("hray")!;
  const body: DrawingBody = { kind: "hray", a: { t: c.t(400), p: 700 } };

  it("is placed with one click and runs from its point to the right edge", () => {
    expect(tool.placement.clicks).toBe(1);
    expect(tool.create([at(400, 300)], c)).toEqual(body);
    expect(tool.timeSpan(body)).toEqual([c.t(400), Infinity]);
    expect(tool.axisPrices!(body)).toEqual([700]);
    const g = tool.layout(body, c);
    expect(tool.handles(g)).toEqual([{ x: 400, y: 300 }]);
    expect(tool.hitTest(g, 990, 304, 6)).toBe(true);
    expect(tool.hitTest(g, 396, 300, 6)).toBe(true);
    // Not left of its point.
    expect(tool.hitTest(g, 380, 300, 6)).toBe(false);
    expect(tool.touches(g, { left: 500, top: 290, right: 600, bottom: 310 })).toBe(true);
    expect(tool.touches(g, { left: 100, top: 290, right: 300, bottom: 310 })).toBe(false);
  });

  it("moves its point by the handle and by the body", () => {
    expect(tool.moveHandle(body, 0, at(200, 100), false)).toEqual({ kind: "hray", a: { t: c.t(200), p: 900 } });
    expect(tool.moveBy(body, mover(10, 50))).toEqual({ kind: "hray", a: { t: c.t(410), p: 650 } });
  });
});

describe("vline", () => {
  const tool = toolFor("vline")!;

  it("is placed at the open of the bar under the click and tags its time", () => {
    const body = tool.create([at(503, 300)], c);
    expect(body).toEqual({ kind: "vline", t: c.t(500) });
    expect(tool.axisTimes!(body)).toEqual([c.t(500)]);
    expect(tool.timeSpan(body)).toEqual([c.t(500), c.t(500)]);
    const g = tool.layout(body, c);
    expect(tool.handles(g)).toEqual([{ x: 500, y: 500 }]);
    expect(tool.hitTest(g, 504, 20, 6)).toBe(true);
    expect(tool.hitTest(g, 510, 20, 6)).toBe(false);
    expect(tool.touches(g, { left: 450, top: 10, right: 550, bottom: 20 })).toBe(true);
    expect(tool.touches(g, { left: 510, top: 10, right: 550, bottom: 20 })).toBe(false);
  });

  it("moves by time only", () => {
    const body: DrawingBody = { kind: "vline", t: c.t(500) };
    expect(tool.moveBy(body, mover(20, 70))).toEqual({ kind: "vline", t: c.t(520) });
    expect(tool.moveHandle(body, 0, at(300, 10), false)).toEqual({ kind: "vline", t: c.t(300) });
  });
});

describe("channel", () => {
  const tool = toolFor("channel")!;
  // Base from (100, 400) to (300, 200) px: 600 to 800 ticks; c 100 ticks above the base at x = 200.
  const body = tool.create([at(100, 400), at(300, 200), at(200, 200)], c) as Extract<DrawingBody, { kind: "channel" }>;

  it("is placed with three clicks: the base, then the parallel through the third point", () => {
    expect(tool.placement.clicks).toBe(3);
    expect(body).toEqual({ kind: "channel", a: at(100, 400), b: at(300, 200), c: at(200, 200), extendLeft: false, extendRight: false, mid: true });
    // While the second point is placed, the parallel lies on the base line.
    const two = tool.create([at(100, 400), at(300, 200)], c);
    expect(tool.layout(two, c)).toMatchObject({ mid: null });
    const g = tool.layout(body, c) as ChannelGeom;
    expect([g.par.ay, g.par.by]).toEqual([300, 100]);
    expect([g.mid!.ay, g.mid!.by]).toEqual([350, 150]);
    expect(tool.handles(g)).toEqual([
      { x: 100, y: 400 },
      { x: 300, y: 200 },
      { x: 100, y: 300 },
      { x: 300, y: 100 },
      { x: 200, y: 300 },
    ]);
    expect(tool.grip).toBe(4);
  });

  it("is hit on either line and inside the band, not outside it", () => {
    const g = tool.layout(body, c);
    expect(tool.hitTest(g, 200, 302, 6)).toBe(true);
    expect(tool.hitTest(g, 200, 202, 6)).toBe(true);
    expect(tool.hitTest(g, 200, 250, 6)).toBe(true);
    expect(tool.hitTest(g, 200, 100, 6)).toBe(false);
    expect(tool.hitTest(g, 350, 100, 6)).toBe(false);
    expect(tool.hitTest(tool.layout({ ...body, extendRight: true }, c), 350, 100, 6)).toBe(true);
    expect(tool.touches(g, { left: 190, top: 240, right: 210, bottom: 260 })).toBe(true);
    expect(tool.touches(g, { left: 600, top: 240, right: 610, bottom: 260 })).toBe(false);
  });

  it("changes only the offset by a handle of the parallel, and keeps it when the base moves", () => {
    const wider = tool.moveHandle(body, 3, at(250, 150), false) as typeof body;
    expect(wider).toEqual({ ...body, c: { t: body.b.t, p: 850 } });
    // On the base line: not a channel.
    expect(tool.moveHandle(body, 2, at(10, 400), false)).toBe(body);
    const moved = tool.moveHandle(body, 1, at(300, 100), false) as typeof body;
    expect(moved.b).toEqual(at(300, 100));
    const g = tool.layout(moved, c) as ChannelGeom;
    expect([g.par.ay, g.par.by]).toEqual([300, 0]);
    expect(tool.moveBy(body, mover(10, -10))).toEqual({ ...body, a: at(110, 390), b: at(310, 190), c: at(210, 190) });
  });
});

describe("log channel", () => {
  const tool = toolFor("channel")!;
  // Base 100 -> 400 ticks over 50 hours, c at 25 hours on 300: the ratio 300 / 200 = 1.5.
  const body: Extract<DrawingBody, { kind: "channel" }> = {
    kind: "channel",
    a: { t: 0, p: 100 },
    b: { t: 50 * H, p: 400 },
    c: { t: 25 * H, p: 300 },
    extendLeft: false,
    extendRight: false,
    mid: true,
    log: true,
  };
  const logC = new Coords(times, 100, { barWidth: 10, rightIndex: 99 }, new PriceScale(50, 1000, 1000, "log"), 1000, 1000, H);

  it("keeps its width as a ratio: straight and parallel on a log scale, the middle at the geometric mean", () => {
    const g = tool.layout(body, logC) as ChannelGeom;
    expect([g.base.seg, g.par.seg, g.mid!.seg].every((s) => s !== null)).toBe(true);
    expect([g.par.ay, g.par.by]).toEqual([logC.y(150), logC.y(600)]);
    expect(g.mid!.ay).toBeCloseTo(logC.y(Math.sqrt(100 * 150)), 9);
    // The same gap in px at both ends.
    expect(g.base.ay - g.par.ay).toBeCloseTo(g.base.by - g.par.by, 9);
  });

  it("curves on a linear scale, and is hit on its curve and inside it", () => {
    const g = tool.layout(body, c) as ChannelGeom;
    expect(g.base.seg).toBeNull();
    expect(g.base.runs).not.toBeNull();
    // At 25 hours the base is at 200 ticks and the parallel at 300, the chord between the anchors at 250 and 375.
    const x = c.x(25 * H);
    expect(tool.hitTest(g, x, c.y(200), 3)).toBe(true);
    expect(tool.hitTest(g, x, c.y(250), 3)).toBe(true);
    expect(tool.hitTest(g, x, c.y(320), 3)).toBe(false);
    expect(tool.handles(g)[4]!.y).toBeCloseTo(c.y(200), 0);
  });

  it("draws a linear channel with a middle line between odd prices on a log scale", () => {
    // The middle line's anchors are halves of a tick: 100.5 and 300.5.
    const odd = { ...body, log: undefined, c: { t: 25 * H, p: 251 } };
    const g = tool.layout(odd, logC) as ChannelGeom;
    expect(g.mid!.runs).not.toBeNull();
    // The base is at 250 at 25 hours and the parallel at 251: the middle at 250.5.
    expect(g.mid!.yAt(logC.x(25 * H))).toBeCloseTo(logC.y(250.5), 3);
  });

  it("keeps the ratio when its base moves", () => {
    const moved = tool.moveHandle(body, 1, { t: 50 * H, p: 900 }, false) as typeof body;
    // The base is at 300 at 25 hours now: c goes to 450.
    expect(moved.c).toEqual({ t: 25 * H, p: 450 });
  });
});

describe("text", () => {
  const text = toolById("text")!;
  type T = Extract<DrawingBody, { kind: "text" }>;

  it("places a label at the click, medium, waiting for its text, with no width or dash", () => {
    const b = text.create([at(500, 400)], c) as T;
    expect(b).toEqual({ kind: "text", a: at(500, 400), text: "", size: 1 });
    expect(text.style).toEqual({ width: false, dash: false });
    expect(text.text?.max).toBe(TEXT_MAX_CHARS);
    // Characters, not bytes: Cyrillic gets the same room as Latin.
    expect(text.text?.count("жж")).toBe(2);
    expect(text.text?.titleKey).toBe("text.title");
  });

  it("is a box from its anchor down and right, hit inside it", () => {
    const body: T = { kind: "text", a: at(500, 400), text: "ab\ncd", size: 1 };
    const g = text.layout(body, c) as { x: number; y: number; w: number; h: number; lines: string[] };
    expect(g.lines).toEqual(["ab", "cd"]);
    expect([g.x, g.y]).toEqual([500, 400]);
    expect(text.hitTest(g, 505, 405, 0)).toBe(true);
    expect(text.hitTest(g, 495, 405, 0)).toBe(false);
    expect(text.hitTest(g, 505, 395, 0)).toBe(false);
    // Taller for a larger size.
    const big = text.layout({ ...body, size: 2 }, c) as { h: number };
    expect(big.h).toBeGreaterThan(g.h);
    expect(text.handles(g)).toEqual([]);
    expect(text.text?.at(g)).toEqual({ x: 500, y: 400 + g.h });
  });

  it("wraps a long line at spaces, and inside a word only when the word alone is too wide", () => {
    const w = (s: string) => s.length;
    expect(wrapText(["one two three"], 7, w)).toEqual(["one two", "three"]);
    expect(wrapText(["abcdefghij x"], 4, w)).toEqual(["abcd", "efgh", "ij x"]);
    expect(wrapText(["a", "", "b"], 4, w)).toEqual(["a", "", "b"]);
    // A long label on screen: no line wider than the limit, so it ends before the price axis.
    const g = text.layout({ kind: "text", a: at(500, 400), text: "word ".repeat(100).trim(), size: 1 }, c) as { w: number; lines: string[] };
    expect(g.lines.length).toBeGreaterThan(1);
    expect(g.w).toBeLessThanOrEqual(TEXT_MAX_WIDTH + 12);
  });

  it("moves its anchor by its body and keeps its text and size", () => {
    const body: T = { kind: "text", a: at(500, 400), text: "hi", size: 2 };
    expect(text.moveBy(body, mover(100, -50))).toEqual({ ...body, a: at(600, 350) });
  });

  it("cuts typed text to what the engine takes", () => {
    expect(clampLabelText("a\r\nb\rc")).toBe("a\nb\nc");
    expect(clampLabelText("a\tb\u0007")).toBe("a b ");
    expect(clampLabelText("1\n2\n3\n4\n5\n6\n7\n8\n9")).toBe("1\n2\n3\n4\n5\n6\n7\n8");
    expect(clampLabelText("ж".repeat(600))).toBe("ж".repeat(500));
  });
});

describe("arrow", () => {
  const arrow = toolById("arrow")!;
  type Ar = Extract<DrawingBody, { kind: "arrow" }>;
  const body: Ar = { kind: "arrow", a: at(100, 500), b: at(300, 500) };
  /** A context that records the head it fills. */
  function painted(width: number) {
    const g = arrow.layout(body, c) as { head: number[] | null };
    const fills: number[][] = [];
    let pts: number[] = [];
    const ctx = {
      stroke() {},
      setLineDash() {},
      beginPath: () => (pts = []),
      moveTo: (x: number, y: number) => pts.push(x, y),
      lineTo: (x: number, y: number) => pts.push(x, y),
      closePath() {},
      fill: () => fills.push(pts),
      fillStyle: "",
    } as unknown as CanvasRenderingContext2D;
    (globalThis as { Path2D?: unknown }).Path2D ??= class {
      moveTo() {}
      lineTo() {}
    };
    arrow.paint(ctx, g, { width, color: "#fff" } as never);
    return { g, fills };
  }

  it("places a tail and a head, with three handles and the middle as the grip", () => {
    expect(arrow.create([at(100, 500), at(300, 500)], c)).toEqual(body);
    const g = arrow.layout(body, c);
    expect(arrow.handles(g)).toEqual([{ x: 100, y: 500 }, { x: 300, y: 500 }, { x: 200, y: 500 }]);
    expect(arrow.grip).toBe(2);
  });

  it("fills a head 6 + 2·width px long at its tip, hit inside it and on the line", () => {
    const { g, fills } = painted(2);
    // 10 px long, 5 px to each side of the line.
    expect(fills).toEqual([[300, 500, 290, 505, 290, 495]]);
    expect(arrow.hitTest(g, 293, 503, 0)).toBe(true);
    expect(arrow.hitTest(g, 297, 503, 0)).toBe(false);
    expect(arrow.hitTest(g, 200, 501, 2)).toBe(true);
    expect(arrow.hitTest(g, 200, 510, 2)).toBe(false);
    expect(arrow.hitTest(g, 305, 500, 2)).toBe(false);
  });

  it("moves and reshapes like a trend line; the head cannot sit on the tail", () => {
    expect(arrow.moveBy(body, mover(10, -20))).toEqual({ kind: "arrow", a: at(110, 480), b: at(310, 480) });
    expect(arrow.moveHandle(body, 1, at(400, 300), true)).toEqual({ ...body, b: at(400, 500) });
    expect(arrow.moveHandle(body, 1, at(100, 500), false)).toBe(body);
  });
});

describe("hline", () => {
  const tool = toolFor("hline")!;

  it("is placed with one click at the click's price", () => {
    expect(tool.placement.clicks).toBe(1);
    expect(tool.create([at(500, 300)], c)).toEqual({ kind: "hline", p: 700 });
    expect(tool.timeSpan({ kind: "hline", p: 700 })).toEqual([-Infinity, Infinity]);
    expect(tool.axisPrices!({ kind: "hline", p: 700 })).toEqual([700]);
  });

  it("is hit along the whole width, within the tolerance", () => {
    const g = tool.layout({ kind: "hline", p: 700 }, c);
    expect(tool.hitTest(g, 5, 303, 6)).toBe(true);
    expect(tool.hitTest(g, 995, 297, 6)).toBe(true);
    expect(tool.hitTest(g, 500, 310, 6)).toBe(false);
    expect(tool.handles(g)).toEqual([{ x: 500, y: 300 }]);
  });

  it("moves by price only", () => {
    const body: DrawingBody = { kind: "hline", p: 700 };
    expect(tool.moveBy(body, mover(40, 50))).toEqual({ kind: "hline", p: 650 });
    expect(tool.moveHandle(body, 0, at(10, 100), false)).toEqual({ kind: "hline", p: 900 });
  });
});

describe("trend", () => {
  const tool = toolFor("trend")!;
  const body = (extendLeft = false, extendRight = false): DrawingBody => ({
    kind: "trend",
    a: at(500, 500),
    b: at(600, 400),
    extendLeft,
    extendRight,
  });

  it("is placed with two clicks", () => {
    expect(tool.placement.clicks).toBe(2);
    expect(tool.create([at(500, 500), at(600, 400)], c)).toEqual(body());
    // The preview before the second point is a zero-length line.
    const one = tool.create([at(500, 500)], c);
    expect(one).toMatchObject({ kind: "trend", a: at(500, 500), b: at(500, 500) });
  });

  it("spans its anchors, or to the edge on an extended side", () => {
    const a = c.t(500);
    const b = c.t(600);
    expect(tool.timeSpan(body())).toEqual([a, b]);
    expect(tool.timeSpan(body(true, false))).toEqual([-Infinity, b]);
    expect(tool.timeSpan(body(false, true))).toEqual([a, Infinity]);
    // Extending means left and right on screen, whichever anchor comes first.
    const reversed: DrawingBody = { kind: "trend", a: at(600, 400), b: at(500, 500), extendLeft: false, extendRight: true };
    expect(tool.timeSpan(reversed)).toEqual([a, Infinity]);
    const g = tool.layout(reversed, c);
    expect(tool.hitTest(g, 700, 300, 6)).toBe(true);
    expect(tool.hitTest(g, 400, 600, 6)).toBe(false);
  });

  it("is hit near the segment, and past it only where extended", () => {
    const g = tool.layout(body(), c);
    expect(tool.hitTest(g, 550, 452, 6)).toBe(true);
    expect(tool.hitTest(g, 550, 460, 6)).toBe(false);
    expect(tool.hitTest(g, 700, 300, 6)).toBe(false);
    const right = tool.layout(body(false, true), c);
    expect(tool.hitTest(right, 700, 300, 6)).toBe(true);
    expect(tool.hitTest(right, 400, 600, 6)).toBe(false);
    const left = tool.layout(body(true, false), c);
    expect(tool.hitTest(left, 400, 600, 6)).toBe(true);
    // The ends, then the middle, which moves the whole line.
    expect(tool.handles(g)).toEqual([
      { x: 500, y: 500 },
      { x: 600, y: 400 },
      { x: 550, y: 450 },
    ]);
    expect(tool.grip).toBe(2);
  });

  it("touches a selection box it crosses, also where it is only extended", () => {
    const g = tool.layout(body(), c);
    expect(tool.touches(g, { left: 540, top: 440, right: 560, bottom: 460 })).toBe(true);
    // The box sits on the line's path, but past its end.
    expect(tool.touches(g, { left: 690, top: 290, right: 710, bottom: 310 })).toBe(false);
    expect(tool.touches(tool.layout(body(false, true), c), { left: 690, top: 290, right: 710, bottom: 310 })).toBe(true);
    // Inside the line's bounds but beside it.
    expect(tool.touches(g, { left: 505, top: 405, right: 540, bottom: 440 })).toBe(false);
  });

  it("is not hit or painted when it lies outside the plot", () => {
    const off: DrawingBody = { kind: "trend", a: at(1200, 500), b: at(1300, 400), extendLeft: false, extendRight: false };
    expect(tool.hitTest(tool.layout(off, c), 1250, 450, 6)).toBe(false);
  });

  it("moves both anchors with the body", () => {
    const moved = tool.moveBy(body(), mover(30, -20)) as Extract<DrawingBody, { kind: "trend" }>;
    expect(moved.a).toEqual(at(530, 480));
    expect(moved.b).toEqual(at(630, 380));
    expect(moved.extendLeft).toBe(false);
  });

  it("moves one end with a handle; Shift makes it horizontal", () => {
    const b = body() as Extract<DrawingBody, { kind: "trend" }>;
    expect(tool.moveHandle(b, 1, at(700, 350), false)).toEqual({ ...b, b: at(700, 350) });
    expect(tool.moveHandle(b, 1, at(700, 350), true)).toEqual({ ...b, b: { t: c.t(700), p: b.a.p } });
    expect(tool.moveHandle(b, 0, at(450, 520), true)).toEqual({ ...b, a: { t: c.t(450), p: b.b.p } });
    // Onto the other end: that would be no line at all, so nothing changes.
    expect(tool.moveHandle(b, 0, b.b, false)).toBe(b);
  });
});

type Rect = Extract<DrawingBody, { kind: "rect" }>;
type Fib = Extract<DrawingBody, { kind: "fib" }>;
type BrushBody = Extract<DrawingBody, { kind: "brush" }>;

describe("rect", () => {
  const tool = toolFor("rect")!;
  const body = (extendRight = false): Rect => ({ kind: "rect", a: at(400, 600), b: at(600, 400), extendRight });

  it("is placed with two corners", () => {
    expect(tool.placement).toEqual({ clicks: 2 });
    expect(tool.create([at(400, 600), at(600, 400)], c)).toEqual(body());
    expect(tool.timeSpan(body())).toEqual([c.t(400), c.t(600)]);
    expect(tool.timeSpan(body(true))).toEqual([c.t(400), Infinity]);
  });

  it("is hit on its edges and inside, and runs to the right edge when extended", () => {
    const g = tool.layout(body(), c);
    expect(tool.hitTest(g, 500, 500, 6)).toBe(true);
    expect(tool.hitTest(g, 395, 500, 6)).toBe(true);
    expect(tool.hitTest(g, 500, 610, 6)).toBe(false);
    expect(tool.hitTest(g, 800, 500, 6)).toBe(false);
    expect(tool.hitTest(tool.layout(body(true), c), 990, 500, 6)).toBe(true);
  });

  it("has a handle on every corner and in the middle of every edge", () => {
    expect(tool.handles(tool.layout(body(), c))).toEqual([
      { x: 400, y: 600 },
      { x: 600, y: 600 },
      { x: 600, y: 400 },
      { x: 400, y: 400 },
      // Edges: a's price, b's time, b's price, a's time.
      { x: 500, y: 600 },
      { x: 600, y: 500 },
      { x: 500, y: 400 },
      { x: 400, y: 500 },
    ]);
  });

  it("resizes only one side with an edge handle", () => {
    const b = body();
    // Moving along the edge does nothing; only the side under the handle follows.
    expect(tool.moveHandle(b, 4, at(470, 650), false)).toEqual({ ...b, a: at(400, 650) });
    expect(tool.moveHandle(b, 5, at(700, 450), false)).toEqual({ ...b, b: at(700, 400) });
    expect(tool.moveHandle(b, 6, at(520, 300), false)).toEqual({ ...b, b: at(600, 300) });
    expect(tool.moveHandle(b, 7, at(350, 550), false)).toEqual({ ...b, a: at(350, 600) });
    // An edge may meet the opposite one (a flat zone is still a zone), but not both corners.
    const flat: Rect = { kind: "rect", a: at(400, 500), b: at(600, 500), extendRight: false };
    expect(tool.moveHandle(flat, 5, at(400, 500), false)).toBe(flat);
  });

  it("touches a selection box that overlaps it", () => {
    const g = tool.layout(body(), c);
    expect(tool.touches(g, { left: 590, top: 590, right: 700, bottom: 700 })).toBe(true);
    expect(tool.touches(g, { left: 450, top: 450, right: 460, bottom: 460 })).toBe(true);
    expect(tool.touches(g, { left: 610, top: 300, right: 700, bottom: 700 })).toBe(false);
  });

  it("moves both corners with the body", () => {
    expect(tool.moveBy(body(), mover(30, -20))).toEqual({ ...body(), a: at(430, 580), b: at(630, 380) });
  });

  it("moves the anchors that make up a dragged corner", () => {
    const b = body();
    expect(tool.moveHandle(b, 0, at(350, 650), false)).toEqual({ ...b, a: at(350, 650) });
    // Corner 1 is b's time and a's price.
    expect(tool.moveHandle(b, 1, at(700, 650), false)).toEqual({ ...b, a: at(400, 650), b: at(700, 400) });
    expect(tool.moveHandle(b, 2, at(700, 300), false)).toEqual({ ...b, b: at(700, 300) });
    // Corner 3 is a's time and b's price.
    expect(tool.moveHandle(b, 3, at(350, 300), false)).toEqual({ ...b, a: at(350, 600), b: at(600, 300) });
    // Corner 0 onto corner 2: no zone at all, nothing changes.
    expect(tool.moveHandle(b, 0, b.b, false)).toBe(b);
  });
});

describe("fib", () => {
  const tool = toolFor("fib")!;
  // A move up from 400 to 800 ticks, from x = 300 to x = 700.
  const body: Fib = { kind: "fib", a: at(300, 600), b: at(700, 200), levels: [...FIB_LEVELS] };

  it("is placed from the start to the end of the move with the default levels", () => {
    expect(tool.placement).toEqual({ clicks: 2 });
    expect(tool.create([at(300, 600), at(700, 200)], c)).toEqual(body);
    expect(FIB_LEVELS).toEqual([0, 0.236, 0.382, 0.5, 0.618, 0.786, 1, 1.272, 1.618]);
    expect(tool.timeSpan(body)).toEqual([c.t(300), c.t(700)]);
  });

  it("puts level 0 at the end, 1 at the start and the extensions past the start", () => {
    expect(fibPrice(body, 0)).toBe(800);
    expect(fibPrice(body, 1)).toBe(400);
    expect(fibPrice(body, 0.5)).toBe(600);
    expect(fibPrice(body, 0.618)).toBe(553);
    expect(fibPrice(body, 1.618)).toBe(153);
  });

  it("lays the levels out as prices, so a log scale keeps them right", () => {
    const log = new Coords(times, 100, { barWidth: 10, rightIndex: 99 }, new PriceScale(10_000, 1_000_000, 1000, "log"), 1000, 1000, H, 2);
    const b: Fib = { kind: "fib", a: { t: c.t(300), p: 1000 }, b: { t: c.t(700), p: 3000 }, levels: [0.5] };
    const g = tool.layout(b, log) as unknown as { ys: number[]; labels: string[] };
    expect(g.ys[0]).toBeCloseTo(log.y(2000));
    expect(g.labels).toEqual(["0.5  20.00"]);
  });

  it("labels each level with its price in the instrument's decimals", () => {
    const c2 = new Coords(times, 100, { barWidth: 10, rightIndex: 99 }, new PriceScale(0, 1000, 1000, "linear"), 1000, 1000, H, 2);
    const g = tool.layout(body, c2) as unknown as { labels: string[] };
    expect(g.labels[0]).toBe("0  8.00");
    expect(g.labels[4]).toBe("0.618  5.53");
    expect(g.labels).toHaveLength(9);
  });

  it("is hit on a level line between the two times only", () => {
    const g = tool.layout(body, c);
    // Level 0.5 is at price 600, y = 400.
    expect(tool.hitTest(g, 500, 403, 6)).toBe(true);
    expect(tool.hitTest(g, 500, 380, 6)).toBe(false);
    expect(tool.hitTest(g, 750, 400, 6)).toBe(false);
    // Extension 1.618 below the start.
    expect(tool.hitTest(g, 500, 847, 6)).toBe(true);
    expect(tool.handles(g)).toEqual([
      { x: 300, y: 600 },
      { x: 700, y: 200 },
    ]);
  });

  it("moves with the body and edits an end with a handle", () => {
    expect(tool.moveBy(body, mover(10, 20))).toEqual({ ...body, a: at(310, 620), b: at(710, 220) });
    expect(tool.moveHandle(body, 1, at(800, 100), false)).toEqual({ ...body, b: at(800, 100) });
    expect(tool.moveHandle(body, 0, at(200, 700), true)).toEqual({ ...body, a: { t: c.t(200), p: body.b.p } });
    expect(tool.moveHandle(body, 0, body.b, false)).toBe(body);
  });
});

describe("brush", () => {
  const tool = toolFor("brush")!;
  const stroke = (xs: number[], ys: number[]) => xs.map((x, i) => at(x, ys[i]!));

  it("is a sticky stroke tool", () => {
    expect(tool.placement).toEqual({ clicks: 2, stroke: true });
    expect(tool.sticky).toBe(true);
    const g = tool.layout({ kind: "brush", points: stroke([1, 5, 9], [1, 2, 3]) }, c);
    // Nothing to reshape; the ends are marked while it is selected.
    expect(tool.handles(g)).toEqual([]);
    expect(tool.markers!(g)).toEqual([
      { x: 1, y: 1 },
      { x: 9, y: 3 },
    ]);
  });

  it("touches a selection box one of its segments crosses", () => {
    const g = tool.layout({ kind: "brush", points: stroke([100, 200, 200], [100, 100, 300]) }, c);
    expect(tool.touches(g, { left: 190, top: 150, right: 210, bottom: 160 })).toBe(true);
    expect(tool.touches(g, { left: 120, top: 150, right: 180, bottom: 250 })).toBe(false);
  });

  it("drops the points of a straight stretch", () => {
    const xs = Array.from({ length: 50 }, (_, i) => 100 + i * 4);
    const b = tool.create(stroke(xs, xs.map(() => 500)), c) as BrushBody;
    expect(b.points).toEqual([at(100, 500), at(296, 500)]);
  });

  it("keeps at most 500 points of a long wiggly stroke, with both ends", () => {
    const n = 5000;
    const xs = Array.from({ length: n }, (_, i) => 10 + (i / n) * 980);
    const ys = xs.map((_, i) => 500 + Math.sin(i / 2) * 200 + (i % 5) * 9);
    const raw = stroke(xs, ys);
    const b = tool.create(raw, c) as BrushBody;
    expect(b.points.length).toBeLessThanOrEqual(MAX_BRUSH_POINTS);
    expect(b.points.length).toBeGreaterThan(100);
    expect(b.points[0]).toEqual(raw[0]);
    expect(b.points.at(-1)).toEqual(raw.at(-1));
  });

  it("previews a single point as a dot", () => {
    expect(tool.create([at(5, 5)], c)).toEqual({ kind: "brush", points: [at(5, 5), at(5, 5)] });
  });

  it("is hit near its path only", () => {
    const b: BrushBody = { kind: "brush", points: stroke([100, 200, 200], [100, 100, 300]) };
    const g = tool.layout(b, c);
    expect(tool.timeSpan(b)).toEqual([c.t(100), c.t(200)]);
    expect(tool.hitTest(g, 150, 104, 6)).toBe(true);
    expect(tool.hitTest(g, 203, 250, 6)).toBe(true);
    expect(tool.hitTest(g, 150, 200, 6)).toBe(false);
    expect(tool.hitTest(g, 400, 100, 6)).toBe(false);
  });

  it("moves every point with the body and has nothing to drag at a handle", () => {
    const b: BrushBody = { kind: "brush", points: stroke([100, 200], [100, 150]) };
    expect(tool.moveBy(b, mover(10, 10))).toEqual({ kind: "brush", points: stroke([110, 210], [110, 160]) });
    expect(tool.moveHandle(b, 0, at(5, 5), false)).toBe(b);
  });
});

describe("on a log price scale", () => {
  // The same bars; prices 10 000..1 000 000 ticks over 1000 px, so 1 px is about 0.46 %.
  const lc = new Coords(times, 100, { barWidth: 10, rightIndex: 99 }, new PriceScale(10_000, 1_000_000, 1000, "log"), 1000, 1000, H);
  const la = (x: number, y: number): Anchor => ({ t: lc.t(x), p: lc.p(y) });
  const m = screenMover(lc, 30, 100);
  /** Screen y of every price of a body, in the order they appear. */
  const ys = (b: DrawingBody): number[] => {
    const isAnchor = (v: unknown): v is Anchor => typeof v === "object" && v !== null && "p" in v;
    return Object.entries(b).flatMap(([k, v]) =>
      isAnchor(v)
        ? [lc.y(v.p)]
        : Array.isArray(v) && v.every(isAnchor)
          ? v.map((a) => lc.y(a.p))
          : (k === "p" || k === "stop" || k === "take") && typeof v === "number"
            ? [lc.y(v)]
            : [],
    );
  };
  const bodies: DrawingBody[] = [
    { kind: "hline", p: la(0, 300).p },
    { kind: "trend", a: la(100, 700), b: la(300, 200), extendLeft: false, extendRight: true },
    { kind: "rect", a: la(100, 700), b: la(300, 200), extendRight: false },
    { kind: "fib", a: la(100, 700), b: la(300, 200), levels: [0, 0.5, 1] },
    { kind: "position", side: "long", entry: la(200, 500), stop: la(0, 600).p, take: la(0, 300).p, endT: lc.t(400) },
    { kind: "position", side: "short", entry: la(200, 500), stop: la(0, 400).p, take: la(0, 800).p, endT: lc.t(400) },
    { kind: "brush", points: [la(100, 100), la(150, 400), la(200, 250)] },
    { kind: "hray", a: la(100, 300) },
    { kind: "channel", a: la(100, 700), b: la(300, 500), c: la(200, 400), extendLeft: false, extendRight: false, mid: true },
  ];

  it("moves every price of a body by the same pixels, not by the same ticks", () => {
    for (const b of bodies) {
      const moved = toolFor(b.kind)!.moveBy(b, m);
      const before = ys(b);
      const after = ys(moved);
      for (let i = 0; i < before.length; i++) expect(after[i]! - before[i]!, `${b.kind} ${i}`).toBeCloseTo(100, 0);
      // Prices fall by a share, not by a fixed number of ticks.
      expect(new Set(after.map((y, i) => Math.round(y - before[i]!))).size, b.kind).toBe(1);
    }
    const trend = toolFor("trend")!.moveBy(bodies[1]!, m) as Extract<DrawingBody, { kind: "trend" }>;
    expect(lc.x(trend.a.t)).toBeCloseTo(130, 6);
    const a0 = (bodies[1] as Extract<DrawingBody, { kind: "trend" }>).a;
    const b0 = (bodies[1] as Extract<DrawingBody, { kind: "trend" }>).b;
    expect(a0.p - trend.a.p).not.toBe(b0.p - trend.b.p);
  });

  it("does not move a position past the bottom, where a log scale has no prices", () => {
    const low: DrawingBody = { kind: "position", side: "long", entry: la(200, 990), stop: la(0, 998).p, take: la(0, 900).p, endT: lc.t(400) };
    // 1 tick is the lowest price: entry and stop would meet there.
    const down = screenMover(lc, 0, 5000);
    expect(toolFor("position")!.moveBy(low, down)).toBe(low);
  });

  it("puts a dragged handle at the price under the pointer", () => {
    const trend = bodies[1]!;
    const to = la(250, 650);
    expect(toolFor("trend")!.moveHandle(trend, 1, to, false)).toMatchObject({ b: to });
    // Shift: at the other end's price exactly, whatever the scale.
    const a = (trend as Extract<DrawingBody, { kind: "trend" }>).a;
    expect(toolFor("trend")!.moveHandle(trend, 1, to, true)).toMatchObject({ b: { t: to.t, p: a.p } });
    const long = bodies[4]!;
    expect(toolFor("position")!.moveHandle(long, 0, la(0, 700), false)).toMatchObject({ stop: lc.p(700) });
    // A stop dragged above the entry stays one tick below it.
    const e = (long as Extract<DrawingBody, { kind: "position" }>).entry.p;
    expect(toolFor("position")!.moveHandle(long, 0, la(0, 100), false)).toMatchObject({ stop: e - 1 });
    const fib = bodies[3]!;
    expect(toolFor("fib")!.moveHandle(fib, 0, to, false)).toMatchObject({ a: to });
  });
});

describe("selection box", () => {
  const bodies: DrawingBody[] = [
    { kind: "hline", p: 700 },
    { kind: "fib", a: at(400, 600), b: at(600, 400), levels: [0, 0.5, 1] },
    { kind: "position", side: "long", entry: at(400, 500), stop: c.p(550), take: c.p(400), endT: c.t(600) },
    { kind: "note", t: c.t(500), text: "n" },
  ];
  /** A point on the body: where the tool's own hit test says so. */
  function onBody(body: DrawingBody): { x: number; y: number } {
    const tool = toolFor(body.kind)!;
    const g = tool.layout(body, c);
    for (let y = 0; y <= 1000; y += 2) for (let x = 0; x <= 1000; x += 10) if (tool.hitTest(g, x, y, 0)) return { x, y };
    throw new Error(`no point on ${body.kind}`);
  }

  it("touches every kind through a small box on its body, and not far from it", () => {
    for (const body of bodies) {
      const tool = toolFor(body.kind)!;
      const g = tool.layout(body, c);
      const p = onBody(body);
      expect(tool.touches(g, { left: p.x - 2, top: p.y - 2, right: p.x + 2, bottom: p.y + 2 }), body.kind).toBe(true);
      expect(tool.touches(g, { left: 900, top: 900, right: 990, bottom: 990 }), body.kind).toBe(false);
    }
  });
});
