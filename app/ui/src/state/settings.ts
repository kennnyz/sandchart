import { useSyncExternalStore } from "react";
import { type Backend, toProblem } from "../backend/types";
import { DEFAULTS, LEGACY_KEYS, type SettingKey, type SettingTypes, type SettingValue, withFitting } from "../settings";

/**
 * The app's settings in the UI. The engine keeps them; this holds the values it last sent and the
 * ones being written. A write shows at once and goes back to the stored value when the engine
 * refuses it.
 */
export class SettingsStore {
  /** What the UI shows. */
  private values: SettingTypes = { ...DEFAULTS };
  /** What the engine has. */
  private stored: SettingTypes = { ...DEFAULTS };
  /** The number of the newest write of each key: an older write that fails changes nothing. */
  private readonly writes = new Map<SettingKey, number>();
  private readonly listeners = new Set<(key: SettingKey) => void>();
  /** The last write the engine refused, until the next write: the settings window shows it. */
  failure: { key: SettingKey; message: string } | null = null;

  constructor(
    private readonly backend: Pick<Backend, "setSetting">,
    /** Called with the error of a refused write. */
    private readonly onError: (e: unknown) => void = (e) => console.error("the setting was not saved", e),
  ) {}

  get<K extends SettingKey>(key: K): SettingTypes[K] {
    return this.values[key];
  }

  /** Takes values the engine sent (all of them, or the changed ones). */
  apply(raw: Record<string, unknown>): void {
    const next = withFitting(this.stored, raw);
    this.stored = next;
    for (const key of Object.keys(next) as SettingKey[]) {
      // A key being written keeps the value the user chose; its write settles it.
      if (!this.writes.has(key)) this.show(key, next[key]);
    }
  }

  /** Shows `value` at once and stores it; resolves when the engine answered, also when it refused. */
  async set<K extends SettingKey>(key: K, value: SettingTypes[K]): Promise<void> {
    if (this.values[key] === value) return;
    const n = (this.writes.get(key) ?? 0) + 1;
    this.writes.set(key, n);
    this.failure = null;
    this.show(key, value);
    try {
      await this.backend.setSetting(key, value);
      this.stored = { ...this.stored, [key]: value };
    } catch (e) {
      // Set before the value goes back, so the listeners that hears of it see the reason.
      if (this.writes.get(key) === n) this.failure = { key, message: toProblem(e).message };
      this.onError(e);
    }
    if (this.writes.get(key) !== n) return;
    this.writes.delete(key);
    this.show(key, this.stored[key]);
  }

  /** Calls `cb` with the key of every value that changed. Returns the function that stops it. */
  subscribe(cb: (key: SettingKey) => void): () => void {
    this.listeners.add(cb);
    return () => this.listeners.delete(cb);
  }

  private show(key: SettingKey, value: SettingValue): void {
    if (this.values[key] === value) return;
    this.values = { ...this.values, [key]: value };
    for (const l of this.listeners) l(key);
  }
}

/** The value of `key` in `store`; the component re-renders when it changes. */
export function useSetting<K extends SettingKey>(store: SettingsStore, key: K): SettingTypes[K] {
  return useSyncExternalStore(
    (cb) => store.subscribe((changed) => changed === key && cb()),
    () => store.get(key),
  );
}

/** What a controller needs of the settings. */
export type Prefs = Pick<SettingsStore, "get" | "set">;

/** Settings kept in memory only: for tests, and for a controller made without the app's settings. */
export function memorySettings(initial: Partial<SettingTypes> = {}): SettingsStore {
  const store = new SettingsStore({ setSetting: async () => {} });
  store.apply(initial);
  return store;
}

type SettingsBackend = Pick<Backend, "getSettings" | "importLegacySettings" | "onSettingsChanged">;

/**
 * Fills `store` from the engine and keeps it up to date. On the first start after 0.7 the old
 * `localStorage` preferences are sent to the engine, which imports them once; they are removed
 * here when the engine says the import is done, on this start or on any later one where they
 * are still there (the app may have stopped between the two).
 */
export async function loadSettings(
  store: SettingsStore,
  backend: SettingsBackend,
  storage: Pick<Storage, "getItem" | "removeItem"> | null,
): Promise<void> {
  // Listening first: a change made while the settings are read is not lost.
  await backend.onSettingsChanged((changed) => store.apply(changed));
  let settings = await backend.getSettings();
  if (!settings.legacyImported) {
    const old: Record<string, string> = {};
    for (const key of LEGACY_KEYS) {
      try {
        const v = storage?.getItem(key);
        if (typeof v === "string") old[key] = v;
      } catch {
        // Unreadable storage: nothing to import.
      }
    }
    settings = await backend.importLegacySettings(old);
  }
  if (settings.legacyImported) {
    for (const key of LEGACY_KEYS) {
      try {
        storage?.removeItem(key);
      } catch {
        // They are tried again at the next start.
      }
    }
  }
  store.apply(settings.values);
}
