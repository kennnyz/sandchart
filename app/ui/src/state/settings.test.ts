import { describe, expect, it } from "vitest";
import { DEFAULTS, type SettingKey } from "../settings";
import { SettingsStore } from "./settings";

/** A backend whose `setSetting` calls the test settles by hand. */
function fakeBackend() {
  const calls: { key: string; value: unknown; ok: () => void; fail: (e: unknown) => void }[] = [];
  return {
    calls,
    setSetting: (key: string, value: unknown) =>
      new Promise<void>((ok, fail) => {
        calls.push({ key, value, ok, fail });
      }),
  };
}

function setup() {
  const backend = fakeBackend();
  const errors: unknown[] = [];
  const store = new SettingsStore(backend, (e) => errors.push(e));
  const seen: SettingKey[] = [];
  store.subscribe((k) => seen.push(k));
  return { backend, errors, store, seen };
}

describe("SettingsStore", () => {
  it("starts with the defaults and takes what the engine sends", () => {
    const { store, seen } = setup();
    expect(store.get("appearance.theme")).toBe(DEFAULTS["appearance.theme"]);
    store.apply({ "appearance.theme": "light", "chart.magnet": true, "meta.legacyImported": true });
    expect(store.get("appearance.theme")).toBe("light");
    expect(store.get("chart.magnet")).toBe(true);
    expect(seen).toEqual(["appearance.theme", "chart.magnet"]);
    // A value that does not fit is ignored, the rest is taken.
    store.apply({ "appearance.theme": "blue", "updates.auto": false });
    expect(store.get("appearance.theme")).toBe("light");
    expect(store.get("updates.auto")).toBe(false);
  });

  it("shows a write at once and keeps it when the engine accepts", async () => {
    const { backend, store, seen, errors } = setup();
    const done = store.set("chart.magnet", true);
    expect(store.get("chart.magnet")).toBe(true);
    expect(backend.calls.map((c) => [c.key, c.value])).toEqual([["chart.magnet", true]]);
    backend.calls[0]!.ok();
    await done;
    expect(store.get("chart.magnet")).toBe(true);
    expect(seen).toEqual(["chart.magnet"]);
    expect(errors).toEqual([]);
  });

  it("goes back to the stored value when the engine refuses", async () => {
    const { backend, store, seen, errors } = setup();
    store.apply({ "appearance.theme": "light" });
    const done = store.set("appearance.theme", "dark");
    expect(store.get("appearance.theme")).toBe("dark");
    backend.calls[0]!.fail({ code: "other", message: "no" });
    await done;
    expect(store.get("appearance.theme")).toBe("light");
    expect(seen).toEqual(["appearance.theme", "appearance.theme", "appearance.theme"]);
    expect(errors).toEqual([{ code: "other", message: "no" }]);
  });

  it("does not write a value that is already shown", async () => {
    const { backend, store } = setup();
    await store.set("chart.magnet", false);
    expect(backend.calls).toEqual([]);
  });

  it("lets the newest of two writes of a key decide", async () => {
    const { backend, store } = setup();
    const first = store.set("replay.qtyMode", "quote");
    const second = store.set("replay.qtyMode", "qty");
    expect(backend.calls).toHaveLength(2);
    // The older write fails late: the newer value stays.
    backend.calls[1]!.ok();
    await second;
    backend.calls[0]!.fail("late");
    await first;
    expect(store.get("replay.qtyMode")).toBe("qty");
  });

  it("keeps the value being written when an event arrives meanwhile", async () => {
    const { backend, store } = setup();
    const done = store.set("chart.magnet", true);
    store.apply({ "chart.magnet": false, "updates.auto": false });
    expect(store.get("chart.magnet")).toBe(true);
    expect(store.get("updates.auto")).toBe(false);
    backend.calls[0]!.fail("no");
    await done;
    expect(store.get("chart.magnet")).toBe(false);
  });
});
