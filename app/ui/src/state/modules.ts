import type { Backend, ModuleInfo } from "../backend/types";
import { toProblem } from "../backend/types";

/** A switch or a clearing the engine refused: of which module, what was tried, and its own words. */
export interface ModuleFailure {
  id: string;
  action: "on" | "off" | "clear";
  message: string;
}

type ModuleBackend = Pick<Backend, "getModules" | "setModuleEnabled" | "clearModuleData" | "onModulesChanged">;

/**
 * The modules as the engine has them (ADR 0012): the list for the settings window, and which
 * sources are off for the chart, the watchlist and the alerts. A switch goes to the engine and
 * the list is read back after it and whenever the engine says a module changed.
 */
export class ModuleController {
  list: ModuleInfo[] = [];
  /** The list was read at least once. */
  loaded = false;
  /** The last switch or clearing, when it was refused; null from the next one on. */
  failed: ModuleFailure | null = null;
  /** Why the list could not be read; null once it was. */
  loadError: string | null = null;
  /** The ids of the modules a switch or a clearing is running for. */
  busy = new Set<string>();
  private token = 0;

  constructor(
    private readonly backend: ModuleBackend,
    private readonly onChange: () => void,
  ) {}

  /** Loads the list and listens to the engine; the returned function stops listening. */
  start(): () => void {
    let alive = true;
    let stop: (() => void) | null = null;
    void this.backend
      .onModulesChanged(() => void this.load())
      .then((unlisten) => (alive ? (stop = unlisten) : unlisten()))
      .catch((e: unknown) => console.error("listening to the modules failed", e));
    void this.load();
    return () => {
      alive = false;
      stop?.();
    };
  }

  async load(): Promise<void> {
    const token = ++this.token;
    try {
      const list = await this.backend.getModules();
      if (token !== this.token) return;
      this.list = list;
      this.loaded = true;
      this.loadError = null;
    } catch (e) {
      if (token !== this.token) return;
      console.error("loading the modules failed", e);
      this.loadError = toProblem(e).message;
    }
    this.onChange();
  }

  /** The module that serves `source`, when it is off. */
  offModule(source: string): ModuleInfo | null {
    return this.list.find((m) => !m.enabled && m.sources.includes(source)) ?? null;
  }

  /** A module with pairs that is off while none with pairs is on: the app has no pairs at all. */
  idleModule(): ModuleInfo | null {
    const data = this.list.filter((m) => m.sources.length > 0);
    return data.some((m) => m.enabled) ? null : (data[0] ?? null);
  }

  /** How many hosts the modules that are on may contact. */
  allowedHosts(): number {
    return this.list.filter((m) => m.enabled).reduce((n, m) => n + m.hosts.length, 0);
  }

  setEnabled(id: string, enabled: boolean, consentRev?: number): Promise<void> {
    return this.change(id, enabled ? "on" : "off", () => this.backend.setModuleEnabled(id, enabled, consentRev));
  }

  /** Deletes the cached candles of a module that is off. */
  clear(id: string): Promise<void> {
    return this.change(id, "clear", () => this.backend.clearModuleData(id));
  }

  /** Forgets the refusal: the user has moved on. */
  dismiss(): void {
    if (this.failed === null) return;
    this.failed = null;
    this.onChange();
  }

  private async change(id: string, action: ModuleFailure["action"], run: () => Promise<unknown>): Promise<void> {
    if (this.busy.has(id)) return;
    this.busy.add(id);
    this.failed = null;
    this.onChange();
    try {
      await run();
    } catch (e) {
      console.error("changing a module failed", e);
      this.failed = { id, action, message: toProblem(e).message };
    }
    this.busy.delete(id);
    // One notice for the change and the list read back after it.
    await this.load();
  }
}

/** A `ModuleController` that React components subscribe to (`useSyncExternalStore`). */
export interface ModuleStore {
  state: ModuleController;
  subscribe(cb: () => void): () => void;
  version(): number;
}

export function moduleStore(backend: ModuleBackend): ModuleStore {
  const listeners = new Set<() => void>();
  let version = 0;
  const state = new ModuleController(backend, () => {
    version++;
    for (const l of listeners) l();
  });
  return {
    state,
    subscribe(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    version: () => version,
  };
}
