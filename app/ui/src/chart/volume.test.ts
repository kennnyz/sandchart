import { describe, expect, it } from "vitest";
import { formatVolume, overlayVolumeHeight, volumeAt } from "./volume";

describe("volume over the price", () => {
  it("is 90 px, and a quarter of a low price plot", () => {
    expect(overlayVolumeHeight(700)).toBe(90);
    expect(overlayVolumeHeight(360)).toBe(90);
    expect(overlayVolumeHeight(240)).toBe(60);
    expect(overlayVolumeHeight(0)).toBe(0);
  });
});

describe("volume pane", () => {
  it("labels volumes compactly", () => {
    expect(formatVolume(950, 0)).toBe("950");
    expect(formatVolume(1234, 2)).toBe("12.3");
    expect(formatVolume(1234, 3)).toBe("1.23");
    expect(formatVolume(12_500, 0)).toBe("12.5K");
    expect(formatVolume(3_456_789, 0)).toBe("3.46M");
    expect(formatVolume(123_400_000, 0)).toBe("123M");
    expect(formatVolume(1_200_000_000, 0)).toBe("1.2B");
    expect(formatVolume(0, 3)).toBe("0");
  });

  it("reads the volume at a row: the gap on top is the largest, the bottom is 0", () => {
    const pane = { top: 500, height: 90 };
    expect(volumeAt(pane, 800, 510)).toBe(800);
    expect(volumeAt(pane, 800, 550)).toBe(400);
    expect(volumeAt(pane, 800, 590)).toBe(0);
  });
});
