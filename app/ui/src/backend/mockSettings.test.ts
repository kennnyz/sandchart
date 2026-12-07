import { describe, expect, it } from "vitest";
import fixture from "../../../../crates/core/tests/fixtures/settings.json";
import { DEFAULTS, type SettingKind, type SettingValue } from "../settings";
import { createMockSettings, mockCheckKind, mockCheckSetting, mockImportLegacy } from "./mockSettings";

const error = (c: object) => ("error" in c ? c.error : null);

describe("mock settings (TEST-ONLY copy of sandchart_core::settings)", () => {
  it("checks every fixture value of a key like Rust", () => {
    expect(fixture.cases.length).toBeGreaterThanOrEqual(20);
    for (const c of fixture.cases) expect(mockCheckSetting(c.key, c.value), c.name).toBe(error(c));
  });

  it("checks every fixture value of a kind like Rust", () => {
    for (const c of fixture.kinds) expect(mockCheckKind(c.kind as SettingKind, "x.y", c.value), c.name).toBe(error(c));
  });

  it("imports the old preferences like Rust", () => {
    expect(fixture.legacy.length).toBeGreaterThanOrEqual(5);
    for (const c of fixture.legacy) expect(mockImportLegacy(c.old as Record<string, string>), c.name).toEqual(c.settings);
  });
});

describe("mock settings backend", () => {
  function memory(initial: Record<string, SettingValue> | null = null) {
    let saved = initial;
    return { load: () => saved, save: (all: Record<string, SettingValue>) => (saved = { ...all }), saved: () => saved };
  }

  it("gives the defaults, stores a write and tells the listeners", async () => {
    const store = memory();
    const s = createMockSettings({ store });
    expect(await s.getSettings()).toEqual({ values: DEFAULTS, legacyImported: false });
    const seen: object[] = [];
    await s.onSettingsChanged((c) => seen.push(c));
    await s.setSetting("appearance.theme", "light");
    expect(seen).toEqual([{ "appearance.theme": "light" }]);
    expect(store.saved()).toEqual({ "appearance.theme": "light" });
    expect((await createMockSettings({ store }).getSettings()).values["appearance.theme"]).toBe("light");
  });

  it("refuses what the engine refuses", async () => {
    const s = createMockSettings({});
    await expect(s.setSetting("chart.gridd", true)).rejects.toEqual({ code: "other", message: 'unknown setting "chart.gridd"' });
    await expect(s.setSetting("chart.magnet", "yes")).rejects.toEqual({
      code: "other",
      message: 'the setting "chart.magnet" must be true or false',
    });
    for (const key of ["module.binance.enabled", "meta.legacyImported"]) {
      await expect(s.setSetting(key, true)).rejects.toEqual({
        code: "other",
        message: `the setting ${JSON.stringify(key)} cannot be written as a setting`,
      });
    }
    await expect(createMockSettings({ error: true }).setSetting("chart.magnet", true)).rejects.toMatchObject({ code: "other" });
  });

  it("imports the old preferences once and keeps what is stored", async () => {
    const store = memory({ "chart.magnet": false });
    const s = createMockSettings({ store });
    const seen: object[] = [];
    await s.onSettingsChanged((c) => seen.push(c));
    const after = await s.importLegacySettings({
      "sandchart.theme": "light",
      "sandchart.lang": "de",
      "sandchart.drawings.magnet": "1",
      "sandchart.updates.auto": "0",
    });
    expect(after).toEqual({
      values: { ...DEFAULTS, "appearance.theme": "light", "updates.auto": false },
      legacyImported: true,
    });
    expect(seen).toEqual([{ "appearance.theme": "light", "updates.auto": false }]);
    expect(await s.importLegacySettings({ "sandchart.theme": "dark", "sandchart.replay.qtyMode": "quote" })).toEqual(after);
    expect(seen).toHaveLength(1);
  });
});
