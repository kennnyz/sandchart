// TEST-ONLY: a copy of the settings rules of `sandchart_core::settings` and of the engine's
// `settings.rs` for the browser mock. `mockSettings.test.ts` runs the fixture the Rust test reads.
import { DEFAULTS, LEGACY_IMPORTED, SETTINGS, type SettingKind, type SettingValue, fitsKind, withFitting } from "../settings";
import type { Backend, Settings } from "./types";

function allowed(kind: SettingKind): string {
  if (kind === "bool") return "true or false";
  if (kind === "color") return "a color as #RRGGBB with upper-case letters";
  if ("enum" in kind) return `one of ${kind.enum.map((o) => JSON.stringify(o)).join(", ")}`;
  if ("int" in kind) return `a whole number from ${kind.int.min} to ${kind.int.max}`;
  return `text of at most ${kind.text.maxLen} characters`;
}

/** The message when `value` does not fit `kind`, else null (`Kind::check`). */
export function mockCheckKind(kind: SettingKind, key: string, value: unknown): string | null {
  return fitsKind(kind, value) ? null : `the setting ${JSON.stringify(key)} must be ${allowed(kind)}`;
}

/** The message when `key` is unknown or `value` does not fit it, else null (`settings::check`). */
export function mockCheckSetting(key: string, value: unknown): string | null {
  const def = SETTINGS.find((d) => d.key === key);
  return def ? mockCheckKind(def.kind, key, value) : `unknown setting ${JSON.stringify(key)}`;
}

const LEGACY: [oldKey: string, key: string, map: Record<string, SettingValue>][] = [
  ["sandchart.theme", "appearance.theme", { light: "light" }],
  ["sandchart.lang", "appearance.language", { en: "en", ru: "ru" }],
  ["sandchart.watchlist.visible", "layout.watchlistVisible", { "0": false }],
  ["sandchart.drawings.magnet", "chart.magnet", { "1": true, "0": false }],
  ["sandchart.replay.qtyMode", "replay.qtyMode", { quote: "quote" }],
  ["sandchart.replay.resultsCollapsed", "replay.resultsCollapsed", { "1": true }],
  ["sandchart.updates.auto", "updates.auto", { "0": false }],
];

/** The settings the old `localStorage` preferences stand for (`settings::import_legacy`). */
export function mockImportLegacy(old: Record<string, string>): Record<string, SettingValue> {
  const out: Record<string, SettingValue> = {};
  for (const [oldKey, key, map] of LEGACY) {
    const stored = Object.hasOwn(old, oldKey) ? old[oldKey] : undefined;
    if (stored !== undefined && Object.hasOwn(map, stored)) out[key] = map[stored]!;
  }
  return out;
}

type Stored = Record<string, SettingValue>;

export interface MockSettingsOptions {
  /** Keeps the stored settings across reloads; in memory when absent. */
  store?: { load(): Stored | null; save(all: Stored): void };
  /** Every `setSetting` rejects. */
  error?: boolean;
}

/** The settings part of the mock backend. */
export function createMockSettings(
  opts: MockSettingsOptions,
): Pick<Backend, "getSettings" | "setSetting" | "importLegacySettings" | "onSettingsChanged"> {
  const stored: Stored = opts.store?.load() ?? {};
  const listeners = new Set<(changed: Stored) => void>();
  const problem = (message: string) => ({ code: "other", message });
  const read = (): Settings => {
    return { values: { ...withFitting(DEFAULTS, stored) }, legacyImported: stored[LEGACY_IMPORTED] === true };
  };
  const changed = (c: Stored) => {
    opts.store?.save(stored);
    if (Object.keys(c).length > 0) for (const cb of listeners) cb(c);
  };
  return {
    async getSettings() {
      return read();
    },
    async setSetting(key, value) {
      if (opts.error) throw problem("mock: cannot save the setting");
      if (key.startsWith("module.") || key.startsWith("meta.")) {
        throw problem(`the setting ${JSON.stringify(key)} cannot be written as a setting`);
      }
      const error = mockCheckSetting(key, value);
      if (error) throw problem(error);
      stored[key] = value;
      changed({ [key]: value });
    },
    async importLegacySettings(old) {
      if (stored[LEGACY_IMPORTED] === true) return read();
      const written: Stored = {};
      for (const [key, value] of Object.entries(mockImportLegacy(old))) {
        if (Object.hasOwn(stored, key)) continue;
        stored[key] = value;
        written[key] = value;
      }
      stored[LEGACY_IMPORTED] = true;
      changed(written);
      return read();
    },
    async onSettingsChanged(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
  };
}
