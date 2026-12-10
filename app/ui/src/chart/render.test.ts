import { describe, expect, it } from "vitest";
import type { SeriesSpec } from "../backend/types";
import { formatPrice } from "./format";
import type { IndicatorLayer } from "./indicators";
import { draw, drawCountdown, drawOverlay, drawPriceTags, priceAxisWidth, RenderBuffers, TagLayout, type FrameInput, type Series } from "./render";
import type { IndicatorFrame } from "./renderIndicators";
import { PriceScale } from "./scale";
import { dark } from "./theme";
import { chartType } from "./types/registry";
import { xToIndex } from "./viewport";

/** A 2D context that records property writes and method calls, in order. */
function recordingCtx(): { ctx: CanvasRenderingContext2D; ops: string[] } {
  const ops: string[] = [];
  const target: Record<string, unknown> = {};
  const ctx = new Proxy(target, {
    get(_, key: string) {
      if (key in target) return target[key];
      return (...args: unknown[]) => {
        ops.push(`call:${key}`);
        return key === "measureText" ? { width: String(args[0]).length * 7 } : undefined;
      };
    },
    set(_, key: string, value: unknown) {
      ops.push(`set:${key}=${String(value)}`);
      target[key] = value;
      return true;
    },
  });
  return { ctx: ctx as unknown as CanvasRenderingContext2D, ops };
}

describe("draw order", () => {
  it("draws bands under the candles and lines over them", () => {
    const n = 20;
    const series: Series = {
      time: Float64Array.from({ length: n }, (_, i) => i * 3_600_000),
      open: Float64Array.from({ length: n }, () => 100),
      high: Float64Array.from({ length: n }, () => 120),
      low: Float64Array.from({ length: n }, () => 90),
      close: Float64Array.from({ length: n }, () => 110),
      volume: Float64Array.from({ length: n }, () => 5),
      count: n,
    };
    const line = (id: string, color: number): SeriesSpec => ({ id, label: id, kind: "line", pane: "price", color });
    const layer: IndicatorLayer = {
      instance: "b",
      meta: {
        id: "builtin.bands",
        name: "Bands",
        version: "1.0.0",
        description: "",
        params: [],
        series: [
          line("upper", 0),
          line("lower", 0),
          { id: "fill", label: "fill", kind: { band: ["upper", "lower"] }, pane: "price", color: 3 },
        ],
      },
      colors: {},
      computed: {
        firstTime: 0,
        lastTime: 0,
        series: [
          { id: "upper", data: { values: new Float64Array(n).fill(115) } },
          { id: "lower", data: { values: new Float64Array(n).fill(95) } },
          { id: "fill", data: { values: new Float64Array(0) } },
        ],
        log: "",
      },
      error: null,
      repaints: false,
    };
    const indicators: IndicatorFrame = { layers: [layer], offsets: [0], tickMul: 1, priceH: 400, panes: [] };
    const { ctx, ops } = recordingCtx();
    draw(
      {
        ctx,
        dpr: 1,
        width: 500,
        height: 426,
        axisWidth: 72,
        series,
        shown: series,
        type: chartType("candles"),
        view: { barWidth: 10, rightIndex: n - 1 },
        scale: new PriceScale(80, 130, 400, "linear"),
        priceDecimals: 0,
        tf: "1h",
        historyStart: null,
        theme: dark,
        indicators,
      },
      new RenderBuffers(),
    );
    const band = ops.indexOf(`set:globalAlpha=${dark.bandOpacity}`);
    const candle = ops.indexOf(`set:fillStyle=${dark.upCandle.border}`);
    const lineStroke = ops.indexOf(`set:strokeStyle=${dark.indicatorPalette[0]}`);
    expect(band).toBeGreaterThan(-1);
    expect(candle).toBeGreaterThan(-1);
    expect(lineStroke).toBeGreaterThan(-1);
    expect(band).toBeLessThan(candle);
    expect(lineStroke).toBeGreaterThan(candle);
  });
});

function flatSeries(n: number): Series {
  return {
    time: Float64Array.from({ length: n }, (_, i) => i * 3_600_000),
    open: Float64Array.from({ length: n }, () => 100),
    high: Float64Array.from({ length: n }, () => 120),
    low: Float64Array.from({ length: n }, () => 90),
    close: Float64Array.from({ length: n }, () => 110),
    volume: Float64Array.from({ length: n }, () => 5),
    count: n,
  };
}

function frame(ctx: CanvasRenderingContext2D): FrameInput {
  const n = 200;
  const series = flatSeries(n);
  return {
    ctx,
    dpr: 1,
    width: 500,
    height: 426,
    axisWidth: 72,
    series,
    shown: series,
    type: chartType("candles"),
    view: { barWidth: 10, rightIndex: n - 1 },
    scale: new PriceScale(80, 130, 400, "linear"),
    priceDecimals: 0,
    tf: "1h",
    historyStart: null,
    theme: dark,
    indicators: null,
  };
}

describe("priceAxisWidth", () => {
  it("fits the crosshair label at the top of the scale without a mouse", () => {
    const { ctx } = recordingCtx();
    // Every tick is at most "9 950"; the crosshair at the very top reads "10 000".
    const scale = new PriceScale(9901, 9999.6, 120, "linear");
    const axis = priceAxisWidth(ctx, new RenderBuffers(), 1, scale, 0, NaN);
    expect(axis.widestText).toBe(formatPrice(10_000, 0));
  });
});

describe("overlay", () => {
  it("base frame draws no crosshair and every tick label", () => {
    const { ctx, ops } = recordingCtx();
    const buf = new RenderBuffers();
    draw(frame(ctx), buf);
    expect(ops).not.toContain(`set:fillStyle=${dark.crosshairLabelBg}`);
    expect(buf.priceLabelCount).toBeGreaterThan(0);
    expect(buf.timeLabelCount).toBeGreaterThan(0);
  });

  it("clears, draws the lines and covers the tick labels under the crosshair labels", () => {
    const base = recordingCtx();
    const buf = new RenderBuffers();
    const f = frame(base.ctx);
    draw(f, buf);
    const tickY = buf.priceLabelY[0]!;
    const tickX = buf.timeLabelX[0]!;
    const { ctx, ops } = recordingCtx();
    drawOverlay(f, ctx, { x: tickX, y: tickY + 3, index: Math.round(xToIndex(f.view, tickX, 428)) }, buf);
    expect(ops[0]).toBe("call:setTransform");
    expect(ops).toContain("call:clearRect");
    expect(ops).toContain("call:stroke");
    const cover = ops.indexOf(`set:fillStyle=${dark.bg}`);
    const label = ops.indexOf(`set:fillStyle=${dark.crosshairLabelBg}`);
    expect(cover).toBeGreaterThan(-1);
    expect(label).toBeGreaterThan(cover);
    expect(ops.filter((o) => o === "call:fillText")).toHaveLength(2);
  });

  it("only clears when there is no crosshair", () => {
    const base = recordingCtx();
    const buf = new RenderBuffers();
    const f = frame(base.ctx);
    draw(f, buf);
    const { ctx, ops } = recordingCtx();
    drawOverlay(f, ctx, null, buf);
    expect(ops).toContain("call:clearRect");
    expect(ops).not.toContain("call:stroke");
    expect(ops).not.toContain("call:fillText");
  });
});

/** A context that records every call with its arguments and every property write, as one string. */
function fullRecorder(): { ctx: CanvasRenderingContext2D; text: () => string } {
  const ops: string[] = [];
  const target: Record<string, unknown> = {};
  const ctx = new Proxy(target, {
    get(_, key: string) {
      if (key in target) return target[key];
      return (...args: unknown[]) => {
        ops.push(`${key}(${args.map(String).join(",")})`);
        return key === "measureText" ? { width: String(args[0]).length * 7 } : undefined;
      };
    },
    set(_, key: string, value: unknown) {
      ops.push(`${key}=${String(value)}`);
      target[key] = value;
      return true;
    },
  });
  return { ctx: ctx as unknown as CanvasRenderingContext2D, text: () => ops.join("\n") };
}

/** FNV-1a over the UTF-16 units: a short fingerprint of a long call sequence. */
function fingerprint(s: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16);
}

/** 300 bars that rise and fall, with volume, so both candle sides and the volume are drawn. */
function wavySeries(n: number): Series {
  const s = flatSeries(n);
  for (let i = 0; i < n; i++) {
    const mid = 10_000 + Math.round(800 * Math.sin(i / 9) + 37 * ((i * 7) % 11));
    const open = mid + ((i * 13) % 17) - 8;
    const close = mid + ((i * 29) % 23) - 11;
    s.open[i] = open;
    s.close[i] = close;
    s.high[i] = Math.max(open, close) + ((i * 5) % 31);
    s.low[i] = Math.min(open, close) - ((i * 3) % 29);
    s.volume[i] = 100 + ((i * 37) % 400);
  }
  return s;
}

function defaultFrame(ctx: CanvasRenderingContext2D, barWidth: number): FrameInput {
  const n = 300;
  const series = wavySeries(n);
  return {
    ctx,
    dpr: 2,
    width: 1300,
    height: 626,
    axisWidth: 72,
    series,
    shown: series,
    type: chartType("candles"),
    view: { barWidth, rightIndex: n - 1 },
    scale: new PriceScale(8_900, 11_200, 600, "linear"),
    priceDecimals: 1,
    tf: "1h",
    historyStart: null,
    theme: dark,
    indicators: null,
  };
}

describe("default candles", () => {
  // Recorded before the volume and the chart types moved out of `draw`: the default chart
  // (candles, volume over the price) must keep every pixel.
  it("draws the same calls with bars of 4 px", () => {
    const { ctx, text } = fullRecorder();
    draw(defaultFrame(ctx, 4), new RenderBuffers());
    expect(fingerprint(text())).toBe("f3f3b163");
  });

  it("draws the same calls on the dense path", () => {
    const { ctx, text } = fullRecorder();
    draw(defaultFrame(ctx, 0.75), new RenderBuffers());
    expect(fingerprint(text())).toBe("69ccc5e8");
  });
});

describe("volume modes", () => {
  const volumeFills = (text: string) => text.split("\n").filter((op) => op === `fillStyle=${dark.volumeUp}`).length;

  // The volume colour is also the muted one, so counts are compared with the frame over the price.
  const overlayFills = (() => {
    const { ctx, text } = fullRecorder();
    draw(defaultFrame(ctx, 4), new RenderBuffers());
    return volumeFills(text());
  })();

  it("hidden draws no volume", () => {
    const { ctx, text } = fullRecorder();
    draw({ ...defaultFrame(ctx, 4), volume: "hidden" }, new RenderBuffers());
    expect(volumeFills(text())).toBe(overlayFills - 1);
  });

  it("a pane scales to the largest volume on screen and labels it", () => {
    const { ctx, text } = fullRecorder();
    const indicators: IndicatorFrame = {
      layers: [],
      offsets: [],
      tickMul: 1,
      priceH: 510,
      volume: { top: 510, height: 90 },
      panes: [],
    };
    const buf = new RenderBuffers();
    const f: FrameInput = { ...defaultFrame(ctx, 4), indicators, volume: "pane", qtyScale: 0 };
    draw(f, buf);
    expect(volumeFills(text())).toBe(overlayFills);
    expect(buf.volumeMax).toBe(499);
    const ops = text().split("\n");
    expect(ops.some((op) => op.startsWith("fillText(499,"))).toBe(true);
    expect(ops.some((op) => op.startsWith("fillText(250,"))).toBe(true);

    // The crosshair in the pane reads the volume at its row: a quarter of the way up the bars is a quarter of the largest.
    const over = fullRecorder();
    drawOverlay(f, over.ctx, { x: 100, y: 510 + 10 + 60, index: 10 }, buf);
    expect(over.text().split("\n").some((op) => op.startsWith("fillText(125,"))).toBe(true);
  });

  describe("a volume MA", () => {
    // Half the largest volume on screen (499 ticks) at quantity scale 2.
    const layer: IndicatorLayer = {
      instance: "v",
      meta: {
        id: "builtin.volume_ma",
        name: "Volume MA",
        version: "0.2.0",
        description: "",
        params: [],
        series: [{ id: "ma", label: "MA", kind: "line", pane: "own", color: 1 }],
      },
      colors: {},
      computed: { firstTime: 0, lastTime: 0, series: [{ id: "ma", data: { values: new Float64Array(300).fill(2.495) } }], log: "" },
      error: null,
      repaints: false,
    };
    const frameWith = (ctx: CanvasRenderingContext2D, volume: "overlay" | "pane" | "hidden"): FrameInput => ({
      ...defaultFrame(ctx, 4),
      indicators: {
        layers: [layer],
        offsets: [0],
        tickMul: 1,
        priceH: volume === "pane" ? 510 : 600,
        volume: volume === "pane" ? { top: 510, height: 90 } : null,
        panes: [],
      },
      volume,
      qtyScale: 2,
    });
    /** Device rows of the MA line's points. */
    const rows = (text: string) =>
      new Set(
        text
          .split("\n")
          .filter((op) => /^(moveTo|lineTo)\(/.test(op))
          .map((op) => op.slice(op.indexOf(",") + 1, -1)),
      );
    const stroked = (text: string) => text.split("\n").includes(`strokeStyle=${dark.indicatorPalette[1]}`);

    it("sits halfway up the volume over the price", () => {
      const { ctx, text } = fullRecorder();
      draw(frameWith(ctx, "overlay"), new RenderBuffers());
      // Bars from row 600 up 90 px; half of them is row 555, 1110 device px at dpr 2.
      expect(stroked(text())).toBe(true);
      expect(rows(text()).has("1110")).toBe(true);
    });

    it("sits halfway up the bars of the volume pane", () => {
      const { ctx, text } = fullRecorder();
      draw(frameWith(ctx, "pane"), new RenderBuffers());
      // Bars from row 600 up 80 px (90 less the gap); half of them is row 560.
      expect(rows(text()).has("1120")).toBe(true);
    });

    it("is not drawn while the volume is hidden", () => {
      const { ctx, text } = fullRecorder();
      draw(frameWith(ctx, "hidden"), new RenderBuffers());
      expect(stroked(text())).toBe(false);
    });
  });
});

describe("countdown", () => {
  it("grows the last-price label to two lines and the overlay writes the second", () => {
    const f = defaultFrame(fullRecorder().ctx, 4);
    const lastY = f.scale.toY(f.series.close[f.series.count - 1]!);
    const buf = new RenderBuffers();
    const base = fullRecorder();
    draw({ ...f, ctx: base.ctx, countdown: true }, buf);
    // Under the price: the 14 px line's centre is 16 px below the price row.
    expect(buf.countdownY).toBeCloseTo(lastY + 16, 6);
    expect(base.text()).toContain(`fillRect(2456,${Math.round((lastY - 9) * 2)},144,64)`);
    const over = fullRecorder();
    drawCountdown(over.ctx, f, buf, "41:07");
    expect(over.text()).toContain(`fillText(41:07,2472,${Math.round((lastY + 16) * 2 - 14) + 14})`);

    // Without it nothing is left for the overlay.
    const plain = new RenderBuffers();
    draw(f, plain);
    expect(plain.countdownY).toBeNaN();
  });

  it("opens upwards at the bottom of the price plot", () => {
    const f = defaultFrame(fullRecorder().ctx, 4);
    const last = f.series.close[f.series.count - 1]!;
    // The scale puts the last close 5 px over the bottom.
    const scale = new PriceScale(last - 5 * (2300 / 600), last - 5 * (2300 / 600) + 2300, 600, "linear");
    const buf = new RenderBuffers();
    draw({ ...f, scale, countdown: true }, buf);
    expect(buf.countdownY).toBeCloseTo(scale.toY(last) - 16, 6);
  });
});

describe("TagLayout", () => {
  const h = 18;
  const shared = new TagLayout();
  /** Rows for labels wanted at `ys`; reuses one layout, as frames do. */
  const layoutTags = (ys: number[], _h: number, height: number, block: readonly [number, number] | null) => {
    shared.reset();
    for (const y of ys) shared.push(y);
    shared.layout(_h, height, block);
    return Array.from(shared.out.subarray(0, ys.length));
  };

  it("leaves tags that do not touch where they are", () => {
    expect(layoutTags([100, 50, 300], h, 500, null)).toEqual([100, 50, 300]);
  });

  it("stacks crowded tags around where they want to be, keeping their order", () => {
    // Wanted at 100 and 104: centred on 102, one label apart.
    expect(layoutTags([104, 100], h, 500, null)).toEqual([111, 93]);
    // Three at one price.
    expect(layoutTags([200, 200, 200], h, 500, null)).toEqual([182, 200, 218]);
  });

  it("moves tags off the last-price label to its own side", () => {
    // The last-price label (with its countdown) spans 200..232.
    const block = [200, 232] as const;
    expect(layoutTags([205, 228, 100], h, 500, block)).toEqual([191, 241, 100]);
    // A tag pushed up takes its neighbour above along.
    expect(layoutTags([190, 205], h, 500, block)).toEqual([173, 191]);
  });

  it("keeps tags inside the strip", () => {
    expect(layoutTags([2, 3], h, 500, null)).toEqual([9, 27]);
    expect(layoutTags([499], h, 500, null)).toEqual([491]);
  });

  it("sends tags to the other side when the last-price label leaves no room on theirs", () => {
    // Near the bottom the countdown line sits over the price: 274..306 on a strip of 300.
    expect(layoutTags([295, 260], h, 300, [274, 306])).toEqual([265, 247]);
    // The last price at the very top: nothing fits above it.
    expect(layoutTags([1], h, 500, [-6, 12])).toEqual([21]);
  });

  it("leaves out the tags farthest from the last price when the axis is full", () => {
    // Room for 5 rows (9..81) on a strip of 90; 7 tags wanted at 50.
    const out = layoutTags([50, 50, 50, 50, 50, 50, 50], h, 90, null);
    expect(out.filter(Number.isNaN)).toHaveLength(2);
    expect(out.filter((y) => !Number.isNaN(y))).toEqual([9, 27, 45, 63, 81]);
    // Above a block at 60..78 there is room for 3 (centres 9..51), below it for none (87 > 81).
    const two = layoutTags([10, 20, 30, 40, 50], h, 90, [60, 78]);
    expect(two).toEqual([NaN, NaN, 15, 33, 51]);
  });

  it("grows past its first size", () => {
    const ys = Array.from({ length: 40 }, (_, i) => 10 + i * 20);
    expect(layoutTags(ys, h, 1000, null)).toEqual(ys);
  });

  it("never lets two tags overlap", () => {
    const ys = [10, 12, 14, 300, 305, 310, 311, 312, 480, 495, 499];
    const out = layoutTags(ys, h, 500, [295, 327]);
    const sorted = [...out].sort((a, b) => a - b);
    for (let i = 1; i < sorted.length; i++) expect(sorted[i]! - sorted[i - 1]!).toBeGreaterThanOrEqual(h - 1e-9);
    for (const y of out) expect(y + h / 2 <= 295 || y - h / 2 >= 327).toBe(true);
  });
});

describe("drawPriceTags", () => {
  it("covers the tick labels of every tag before drawing any label, so a tag never wipes its neighbour", () => {
    const f = defaultFrame(fullRecorder().ctx, 4);
    const buf = new RenderBuffers();
    draw(f, buf);
    // Three tags at the price of a tick label: stacked over it and its neighbours.
    const at = Math.round(f.scale.fromY(buf.priceLabelY[1]!));
    for (const color of ["#111111", "#222222", "#333333"]) buf.queueTag(at, color);
    buf.queueTag(at, "#111111");
    const rec = fullRecorder();
    drawPriceTags(rec.ctx, { ...f, ctx: rec.ctx }, buf);
    const ops = rec.text().split("\n");
    const labels = ops.flatMap((op, i) => (/^fillStyle=#[123]{6}$/.test(op) ? [i] : []));
    // The duplicate is drawn once.
    expect(labels).toHaveLength(3);
    // After the first label nothing is filled with the chart ground any more: no cover lands on a drawn tag.
    let style = "";
    for (const op of ops.slice(labels[0]!)) {
      if (op.startsWith("fillStyle=")) style = op;
      else if (op.startsWith("fillRect(")) expect(style).not.toBe(`fillStyle=${f.theme.bg}`);
    }
    // Before it, the tick labels under the stack were covered.
    expect(ops.slice(0, labels[0]!).some((op) => op.startsWith("fillRect("))).toBe(true);
    expect(buf.tagCount).toBe(0);
  });
});
