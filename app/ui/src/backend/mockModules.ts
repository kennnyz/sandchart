// TEST-ONLY: a copy of the module registry (`sandchart_data::modules::REGISTRY`) and of the
// engine's module rules for the browser mock. `mockModules.test.ts` checks the copy against the
// snapshot the Rust test reads (`crates/data/tests/fixtures/modules.json`).
import type { Backend, DataInfo, ModuleHost, ModuleInfo, Problem } from "./types";

export type MockModuleDef = Omit<ModuleInfo, "enabled" | "candles">;

const host = (scheme: ModuleHost["scheme"], name: string, port: number, role: ModuleHost["role"], purpose: string): ModuleHost => ({
  scheme,
  name,
  port,
  role,
  purpose,
});

export const MOCK_REGISTRY: readonly MockModuleDef[] = [
  {
    id: "binance",
    rev: 1,
    switch: "default_on",
    hosts: [
      host("https", "data-api.binance.vision", 443, "primary", "market_data"),
      host("https", "api.binance.com", 443, "fallback", "market_data"),
      host("https", "api-gcp.binance.com", 443, "fallback", "market_data"),
      host("https", "api1.binance.com", 443, "fallback", "market_data"),
      host("https", "api2.binance.com", 443, "fallback", "market_data"),
      host("https", "api3.binance.com", 443, "fallback", "market_data"),
      host("https", "api4.binance.com", 443, "fallback", "market_data"),
      host("wss", "data-stream.binance.vision", 443, "primary", "live_candles"),
      host("wss", "stream.binance.com", 9443, "fallback", "live_candles"),
      host("wss", "stream.binance.com", 443, "fallback", "live_candles"),
    ],
    sources: ["binance"],
  },
  {
    id: "lighter",
    rev: 1,
    switch: "opt_in",
    hosts: [
      host("https", "mainnet.zklighter.elliot.ai", 443, "primary", "market_data"),
      host("wss", "mainnet.zklighter.elliot.ai", 443, "primary", "live_candles"),
    ],
    sources: ["lighter"],
  },
  {
    id: "updates",
    rev: 1,
    switch: "fixed",
    hosts: [
      host("https", "github.com", 443, "primary", "update_check"),
      host("https", "*.githubusercontent.com", 443, "on_demand", "update_file"),
    ],
    sources: [],
  },
];

/**
 * A module the app does not have: off until turned on, as the exchange modules of later
 * versions will be. The page parameter `mockModules=example` adds it. Its hosts are made up.
 */
export const MOCK_OPT_IN: MockModuleDef = {
  id: "example",
  rev: 1,
  switch: "opt_in",
  hosts: [host("https", "api.example.test", 443, "primary", "market_data"), host("wss", "ws.example.test", 443, "primary", "live_candles")],
  sources: ["example"],
};

/** The mock's instruments have this source; it stands for the source of module `binance`. */
export const MOCK_SOURCE = "mock";

/** The engine's error for a pair whose module is off (`EngineError::ModuleOff`). */
export function moduleOffProblem(module: string): Problem {
  return { code: "module_off", message: `the module ${JSON.stringify(module)} is off; turn it on in the settings` };
}

export type StoredModuleState = Record<string, boolean | number>;

export interface MockModulesOptions {
  /** Keeps which modules are on across reloads; in memory when absent. */
  store?: { load(): StoredModuleState | null; save(all: StoredModuleState): void };
  /** Adds `MOCK_OPT_IN` to the registry. */
  optIn?: boolean;
  /** Candles a module with data has cached until it is cleared. */
  candles?: number;
  /** Every `setModuleEnabled` rejects. */
  error?: boolean;
}

export interface MockModules {
  api: Pick<Backend, "getModules" | "setModuleEnabled" | "clearModuleData" | "getDataInfo" | "onModulesChanged">;
  /** The id of the module of `source` when it is off, else null. */
  off(source: string): string | null;
  /** Whether the cached candles of `source` were cleared and its module is still off. */
  cleared(source: string): boolean;
  /** Called after a module was turned on or off, with its sources. */
  onSwitch(cb: (sources: string[], enabled: boolean) => void): void;
}

/** The modules part of the mock backend. */
export function createMockModules(opts: MockModulesOptions): MockModules {
  const stored: StoredModuleState = opts.store?.load() ?? {};
  const cleared = new Set<string>();
  const listeners = new Set<() => void>();
  let switched: (sources: string[], enabled: boolean) => void = () => {};
  const problem = (message: string): Problem => ({ code: "other", message });
  const registry: MockModuleDef[] = MOCK_REGISTRY.map((m) => (m.id === "binance" ? { ...m, sources: [MOCK_SOURCE] } : m));
  if (opts.optIn) registry.splice(1, 0, MOCK_OPT_IN);
  // `ModuleDef::enabled`.
  const consentKey = (id: string) => `${id}.consentRev`;
  const enabled = (m: MockModuleDef) => {
    if (m.switch === "fixed") return true;
    if (m.switch === "opt_in") return stored[m.id] === true && stored[consentKey(m.id)] === m.rev;
    return stored[m.id] !== false;
  };
  const find = (id: string) => {
    const m = registry.find((x) => x.id === id);
    if (!m) throw problem(`no module ${JSON.stringify(id)}`);
    return m;
  };
  const candles = (m: MockModuleDef) => (m.sources.includes(MOCK_SOURCE) && !cleared.has(m.id) ? (opts.candles ?? 0) : 0);
  const changed = () => {
    for (const cb of listeners) cb();
  };
  const info: DataInfo = { dataDir: "/Users/mock/Library/Application Support/Sandchart", dbBytes: 48_234_496 };
  return {
    api: {
      async getModules() {
        return registry.map((m) => ({ ...structuredClone(m), enabled: enabled(m), candles: candles(m) }));
      },
      async setModuleEnabled(id, on, consentRev) {
        const m = find(id);
        if (m.switch === "fixed") throw problem(`the module ${JSON.stringify(id)} is always on`);
        if (opts.error) throw problem("mock: cannot save the module state");
        if (enabled(m) === on) return;
        if (on && m.switch === "opt_in") {
          if (consentRev !== m.rev) throw problem(`confirm the network hosts of module ${JSON.stringify(id)} revision ${m.rev}`);
          stored[consentKey(id)] = consentRev;
        }
        stored[id] = on;
        opts.store?.save(stored);
        // Candles are fetched again once the module is on.
        if (on) cleared.delete(id);
        switched(m.sources, on);
        changed();
      },
      async clearModuleData(id) {
        const m = find(id);
        if (enabled(m)) throw problem(`turn the module ${JSON.stringify(id)} off before its data is cleared`);
        const removed = candles(m);
        cleared.add(id);
        changed();
        return removed;
      },
      async getDataInfo() {
        return { ...info };
      },
      async onModulesChanged(cb) {
        listeners.add(cb);
        return () => listeners.delete(cb);
      },
    },
    off(source) {
      const m = registry.find((x) => x.sources.includes(source));
      return m && !enabled(m) ? m.id : null;
    },
    cleared(source) {
      const m = registry.find((x) => x.sources.includes(source));
      return m !== undefined && cleared.has(m.id);
    },
    onSwitch(cb) {
      switched = cb;
    },
  };
}
