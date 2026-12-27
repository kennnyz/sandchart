import { describe, expect, it, vi } from "vitest";
import { createMockModules } from "../backend/mockModules";
import { ModuleController } from "./modules";

function setup(opts: Parameters<typeof createMockModules>[0] = { candles: 500, optIn: true }) {
  const mock = createMockModules(opts);
  const onChange = vi.fn();
  const c = new ModuleController(mock.api, onChange);
  return { mock, c, onChange };
}

describe("ModuleController", () => {
  it("loads the list and knows which sources are off", async () => {
    const { c, onChange } = setup();
    expect(c.loaded).toBe(false);
    expect(c.offModule("mock")).toBeNull();
    await c.load();
    expect(c.loaded).toBe(true);
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(c.list.map((m) => m.id)).toEqual(["binance", "example", "lighter", "updates"]);
    expect(c.offModule("mock")).toBeNull();
    expect(c.offModule("example")?.id).toBe("example");
    expect(c.offModule("csv")).toBeNull();
    // The hosts of binance (10) and updates (2); the module that is off adds none.
    expect(c.allowedHosts()).toBe(12);
  });

  it("switches through the backend and reads the list back", async () => {
    const { c } = setup();
    await c.load();
    await c.setEnabled("binance", false);
    expect(c.offModule("mock")?.id).toBe("binance");
    expect(c.failed).toBeNull();
    expect(c.busy.size).toBe(0);
    expect(c.allowedHosts()).toBe(2);
    await c.setEnabled("example", true, 1);
    expect(c.allowedHosts()).toBe(4);
  });

  it("keeps the refusal of a switch and shows the state the engine has", async () => {
    const { c } = setup({ candles: 500, error: true });
    await c.load();
    await c.setEnabled("binance", false);
    expect(c.failed).toEqual({ id: "binance", action: "off", message: "mock: cannot save the module state" });
    expect(c.list[0]!.enabled).toBe(true);
    await c.clear("binance");
    expect(c.failed).toEqual({ id: "binance", action: "clear", message: 'turn the module "binance" off before its data is cleared' });
  });

  it("clears a module that is off and forgets the error after a success", async () => {
    const { c } = setup();
    await c.load();
    await c.clear("binance");
    expect(c.failed).not.toBeNull();
    // The next action takes the refusal away as it starts, not only when it succeeds.
    const switching = c.setEnabled("binance", false);
    expect(c.failed).toBeNull();
    await switching;
    expect(c.failed).toBeNull();
    await c.clear("binance");
    expect(c.list[0]!.candles).toBe(0);
  });

  it("names the module to turn on when no module with pairs is on", async () => {
    const { c } = setup();
    expect(c.idleModule()).toBeNull();
    await c.load();
    // `example` is off, but binance serves pairs.
    expect(c.idleModule()).toBeNull();
    await c.setEnabled("binance", false);
    expect(c.idleModule()?.id).toBe("binance");
    await c.setEnabled("example", true, 1);
    expect(c.idleModule()).toBeNull();
  });

  it("forgets a refusal when it is dismissed", async () => {
    const { c, onChange } = setup({ candles: 500, error: true });
    await c.load();
    await c.setEnabled("binance", false);
    onChange.mockClear();
    c.dismiss();
    expect(c.failed).toBeNull();
    expect(onChange).toHaveBeenCalledTimes(1);
    c.dismiss();
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("follows a change made elsewhere while it listens", async () => {
    const { mock, c } = setup();
    const stop = c.start();
    await vi.waitFor(() => expect(c.loaded).toBe(true));
    await mock.api.setModuleEnabled("binance", false);
    await vi.waitFor(() => expect(c.offModule("mock")?.id).toBe("binance"));
    stop();
    await mock.api.setModuleEnabled("binance", true);
    await new Promise((r) => setTimeout(r, 10));
    expect(c.offModule("mock")?.id).toBe("binance");
  });

  it("says why the list could not be read", async () => {
    const c = new ModuleController(
      {
        getModules: () => Promise.reject({ code: "other", message: "database is locked" }),
        setModuleEnabled: () => Promise.resolve(),
        clearModuleData: () => Promise.resolve(0),
        onModulesChanged: () => Promise.resolve(() => {}),
      },
      () => {},
    );
    const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
    await c.load();
    quiet.mockRestore();
    expect(c.loaded).toBe(false);
    expect(c.loadError).toBe("database is locked");
  });
});
