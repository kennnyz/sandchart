import { describe, expect, it } from "vitest";
import { overlayVolumeHeight } from "./volume";

describe("volume over the price", () => {
  it("is 90 px, and a quarter of a low price plot", () => {
    expect(overlayVolumeHeight(700)).toBe(90);
    expect(overlayVolumeHeight(360)).toBe(90);
    expect(overlayVolumeHeight(240)).toBe(60);
    expect(overlayVolumeHeight(0)).toBe(0);
  });
});
