import { describe, expect, it } from "vitest";
import fixture from "../../../crates/core/tests/fixtures/settings.json";
import { DEFAULTS, LEGACY_IMPORTED, LEGACY_KEYS, SETTINGS, type SettingKind, fitsKind, parseLastInstrument, withFitting } from "./settings";

describe("the UI's settings table", () => {
  it("is the table of the fixture the Rust test reads", () => {
    expect(SETTINGS).toEqual(fixture.keys);
    expect(LEGACY_KEYS).toEqual(fixture.legacyKeys);
  });

  it("has a typed default for every key but the engine's own", () => {
    const visible = fixture.keys.filter((k) => !k.key.startsWith("meta."));
    expect(DEFAULTS).toEqual(Object.fromEntries(visible.map((k) => [k.key, k.default])));
    expect(fixture.keys.map((k) => k.key)).toContain(LEGACY_IMPORTED);
  });

  it("accepts and refuses the values Rust does", () => {
    expect(fixture.kinds.length).toBeGreaterThanOrEqual(20);
    for (const c of fixture.kinds) expect(fitsKind(c.kind as SettingKind, c.value), c.name).toBe(!("error" in c));
  });

  it("takes only the values that are settings of the UI and fit", () => {
    expect(withFitting(DEFAULTS, {})).toEqual(DEFAULTS);
    expect(withFitting(DEFAULTS, { "appearance.theme": "light", "chart.magnet": "yes", "meta.legacyImported": true, other: 1 })).toEqual({
      ...DEFAULTS,
      "appearance.theme": "light",
    });
  });
});

describe("the last pair", () => {
  it("reads source/symbol and nothing else", () => {
    expect(parseLastInstrument("binance/BTCUSDT")).toEqual({ source: "binance", symbol: "BTCUSDT" });
    expect(parseLastInstrument("csv/EUR/USD")).toEqual({ source: "csv", symbol: "EUR/USD" });
    for (const bad of ["", "BTCUSDT", "/BTCUSDT", "binance/"]) expect(parseLastInstrument(bad), bad).toBeNull();
  });
});
