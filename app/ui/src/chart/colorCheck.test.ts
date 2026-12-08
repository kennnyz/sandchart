import { describe, expect, it } from "vitest";
import { CANDLE_PRESETS, withCandles } from "./candleColors";
import { checkCandles, contrast, deltaE } from "./colorCheck";
import { dark, light } from "./theme";

describe("contrast and deltaE", () => {
  it("match the WCAG and OKLab references", () => {
    expect(contrast("#FFFFFF", "#000000")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#FFFFFF")).toBeCloseTo(4.48, 2);
    expect(deltaE("#123456", "#123456")).toBe(0);
    expect(deltaE("#FFFFFF", "#000000")).toBeCloseTo(1, 3);
  });

  it("give the numbers of the design's table", () => {
    // Dark ground #1A1A1A, light #FFFFFF.
    expect(contrast("#BBBBBB", dark.bg)).toBeCloseTo(9.07, 1);
    expect(contrast("#2F7F62", dark.bg)).toBeCloseTo(3.59, 1);
    expect(contrast("#E39A3C", dark.bg)).toBeCloseTo(7.42, 1);
    expect(contrast("#1E8E5A", light.bg)).toBeCloseTo(4.14, 1);
    expect(deltaE("#2F7F62", dark.indicatorPalette[2]!)).toBeCloseTo(0.157, 2);
    expect(deltaE("#2F68AE", dark.order)).toBeCloseTo(0.178, 2);
    expect(deltaE("#E39A3C", dark.alert)).toBeCloseTo(0.037, 2);
  });
});

describe("checkCandles", () => {
  for (const theme of [dark, light]) {
    for (const preset of ["classic", "safe"] as const) {
      it(`${preset} passes both rules in the ${theme.name} theme`, () => {
        expect(checkCandles(CANDLE_PRESETS[preset][theme.name], theme)).toEqual([]);
      });
    }
    it(`monochrome outlines are readable in the ${theme.name} theme`, () => {
      // Its grey filled body is the recorded exception to the body rule (ADR 0014).
      expect(checkCandles(CANDLE_PRESETS.mono[theme.name], theme).filter((i) => i.part === "outline")).toEqual([]);
    });
  }

  it("flags bodies in the colours of slots 5 and 4, and a faint outline", () => {
    const issues = checkCandles(
      {
        up: { body: "#94B85E", border: "#56B683", wick: "#56B683" },
        down: { body: "#D9829B", border: "#2A2A2A", wick: "#2A2A2A" },
      },
      dark,
    );
    expect(issues.map((i) => [i.side, i.part, i.near])).toEqual([
      ["up", "body", "slot 5"],
      ["down", "outline", undefined],
      ["down", "body", "slot 4"],
    ]);
  });
});

describe("withCandles", () => {
  it("leaves monochrome as it is and gives a coloured preset its candles and volume", () => {
    expect(withCandles(dark, "mono")).toBe(dark);
    const t = withCandles(light, "classic");
    expect(t.upCandle).toEqual(CANDLE_PRESETS.classic.light.up);
    expect(t.volumeUp).toBe("#1E8E5A");
    expect(t.volumeDown).toBe("#D1493B");
    // Number colours do not follow the preset.
    expect(withCandles(dark, "safe").up).toBe(dark.up);
  });
});
