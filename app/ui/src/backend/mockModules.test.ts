import { describe, expect, it } from "vitest";
import fixture from "../../../../crates/data/tests/fixtures/modules.json";
import en from "../i18n/en.json";
import ru from "../i18n/ru.json";
import { createMockBackend } from "./mock";
import { MOCK_OPT_IN, MOCK_REGISTRY, createMockModules, type StoredModuleState } from "./mockModules";

const BTC = { source: "mock", symbol: "BTCUSDT" };
const problem = (p: Promise<unknown>) => p.then(() => null, (e: { code: string; message: string }) => e);

describe("mock registry (TEST-ONLY copy of sandchart_data::modules::REGISTRY)", () => {
  it("is the snapshot the Rust registry is checked against", () => {
    expect(MOCK_REGISTRY).toEqual(fixture.modules);
  });

  it("has a title, a description and every host purpose in both languages", () => {
    for (const strings of [en, ru] as Record<string, string>[]) {
      for (const m of fixture.modules) {
        expect(strings[`module.${m.id}.title`], m.id).toBeTruthy();
        expect(strings[`module.${m.id}.desc`], m.id).toBeTruthy();
        for (const h of m.hosts) {
          expect(strings[`host.purpose.${h.purpose}`], h.purpose).toBeTruthy();
          expect(strings[`modules.role.${h.role}`], h.role).toBeTruthy();
        }
      }
    }
  });
});

describe("mock modules", () => {
  function memory(initial: StoredModuleState | null = null) {
    let saved = initial;
    return { load: () => saved, save: (all: StoredModuleState) => (saved = { ...all }), saved: () => saved };
  }
  const states = async (m: ReturnType<typeof createMockModules>) => (await m.api.getModules()).map((x) => [x.id, x.enabled, x.candles]);

  it("starts from the switches and gives the binance module the mock's source", async () => {
    const m = createMockModules({ candles: 500, optIn: true });
    expect(await states(m)).toEqual([
      ["binance", true, 500],
      [MOCK_OPT_IN.id, false, 0],
      ["lighter", false, 0],
      ["updates", true, 0],
    ]);
    expect((await m.api.getModules())[0]!.sources).toEqual(["mock"]);
    expect(m.off("mock")).toBeNull();
    expect(m.off(MOCK_OPT_IN.sources[0]!)).toBe(MOCK_OPT_IN.id);
    expect(m.off("csv")).toBeNull();
  });

  it("stores a switch, tells the listeners and refuses what the engine refuses", async () => {
    const store = memory();
    const m = createMockModules({ candles: 500, store });
    let told = 0;
    const switched: [string[], boolean][] = [];
    await m.api.onModulesChanged(() => told++);
    m.onSwitch((sources, on) => switched.push([sources, on]));

    await m.api.setModuleEnabled("binance", false);
    expect(m.off("mock")).toBe("binance");
    expect(store.saved()).toEqual({ binance: false });
    expect(told).toBe(1);
    expect(switched).toEqual([[["mock"], false]]);
    // The same state again changes nothing.
    await m.api.setModuleEnabled("binance", false);
    expect(told).toBe(1);

    expect(await problem(m.api.setModuleEnabled("updates", false))).toEqual({ code: "other", message: 'the module "updates" is always on' });
    expect(await problem(m.api.setModuleEnabled("nope", true))).toEqual({ code: "other", message: 'no module "nope"' });
    // A reload reads the stored state.
    expect(createMockModules({ store }).off("mock")).toBe("binance");
  });

  it("clears only a module that is off, and the candles come back when it is on", async () => {
    const m = createMockModules({ candles: 500 });
    expect(await problem(m.api.clearModuleData("binance"))).toEqual({
      code: "other",
      message: 'turn the module "binance" off before its data is cleared',
    });
    await m.api.setModuleEnabled("binance", false);
    expect(await m.api.clearModuleData("binance")).toBe(500);
    expect(m.cleared("mock")).toBe(true);
    expect((await m.api.getModules())[0]!.candles).toBe(0);
    await m.api.setModuleEnabled("binance", true);
    expect(m.cleared("mock")).toBe(false);
    expect((await m.api.getModules())[0]!.candles).toBe(500);
  });

  it("fails every switch when told to", async () => {
    const m = createMockModules({ error: true });
    expect(await problem(m.api.setModuleEnabled("binance", false))).toEqual({ code: "other", message: "mock: cannot save the module state" });
    expect(m.off("mock")).toBeNull();
  });
});

describe("mock backend with a module off", () => {
  it("serves the cache with a warning and asks nothing live", async () => {
    const b = createMockBackend({ candles: 300 });
    const live: unknown[] = [];
    await b.subscribeLive(BTC, "1h", (e) => live.push(e));
    await b.setAlert({ id: "a1", instrument: BTC, priceScale: 2, kind: { kind: "price", price: 1 }, direction: "cross" });
    let alertsChanged = 0;
    await b.onAlertsChanged(() => alertsChanged++);
    const on = await b.getCandles(BTC, "1h");

    await b.setModuleEnabled("binance", false);
    expect(alertsChanged).toBe(1);
    const off = await b.getCandles(BTC, "1h");
    expect(off.time).toEqual(on.time);
    expect(off.warning).toEqual({ code: "module_off", message: 'the module "binance" is off; turn it on in the settings' });
    expect(await problem(b.subscribeLive(BTC, "1h", () => {}))).toEqual(off.warning);
    // The stream that was open ended.
    b.emitLive({ kind: "candle", time: on.time.at(-1)!, open: 1, high: 1, low: 1, close: 1, volume: 1, closed: false });
    expect(live).toEqual([]);
    expect(await b.searchInstruments("BTC")).toEqual([]);
    expect(await b.getWatchlistQuotes()).toEqual([]);
    expect(await problem(b.setAlert({ id: "a2", instrument: BTC, priceScale: 2, kind: { kind: "price", price: 2 }, direction: "cross" }))).toEqual({
      code: "other",
      message: 'the module "binance" is off: turn it on in the settings to set an alert on its pairs',
    });
    expect((await b.getAlerts()).map((a) => [a.id, a.active])).toEqual([["a1", true]]);

    // Cleared: the page is empty and at its start, still with the warning.
    expect(await b.clearModuleData("binance")).toBe(300);
    const cleared = await b.getCandles(BTC, "1h");
    expect(cleared.time).toEqual([]);
    expect(cleared.atHistoryStart).toBe(true);
    expect(cleared.warning?.code).toBe("module_off");

    await b.setModuleEnabled("binance", true);
    const again = await b.getCandles(BTC, "1h");
    expect(again.time).toEqual(on.time);
    expect(again.warning).toBeNull();
    expect((await b.searchInstruments("BTC")).length).toBeGreaterThan(0);
  });
});
