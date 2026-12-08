/**
 * The app's settings as the UI knows them: every key with its kind and default. The table is a
 * copy of `sandchart_core::settings::SETTINGS`; `settings.test.ts` checks it against the fixture
 * the Rust test reads, so the two cannot drift.
 */

export type SettingValue = boolean | string | number;

export type SettingKind =
  | "bool"
  | { enum: readonly string[] }
  | { int: { min: number; max: number } }
  | { text: { maxLen: number } }
  | "color";

/** The settings the UI reads and writes, with the type of each value. */
export interface SettingTypes {
  "appearance.theme": "dark" | "light";
  "appearance.language": "auto" | "en" | "ru";
  "layout.watchlistVisible": boolean;
  "chart.magnet": boolean;
  "replay.qtyMode": "qty" | "quote";
  "replay.resultsCollapsed": boolean;
  "alerts.sound": boolean;
  "alerts.volume": number;
  "hints.logLine": boolean;
  "updates.auto": boolean;
  "toolbar.linesTool": "trend" | "ray" | "extended" | "hline" | "hray" | "vline" | "channel";
  "toolbar.positionsTool": "long" | "short";
  "toolbar.notesTool": "text" | "arrow" | "note" | "brush";
}

export type SettingKey = keyof SettingTypes;

/** Set once the old `localStorage` preferences were imported; only the engine writes it. */
export const LEGACY_IMPORTED = "meta.legacyImported";

export interface SettingDef {
  key: string;
  kind: SettingKind;
  default: SettingValue;
}

export const SETTINGS: readonly SettingDef[] = [
  { key: "appearance.theme", kind: { enum: ["dark", "light"] }, default: "dark" },
  { key: "appearance.language", kind: { enum: ["auto", "en", "ru"] }, default: "auto" },
  { key: "layout.watchlistVisible", kind: "bool", default: true },
  { key: "chart.magnet", kind: "bool", default: false },
  { key: "replay.qtyMode", kind: { enum: ["qty", "quote"] }, default: "qty" },
  { key: "replay.resultsCollapsed", kind: "bool", default: false },
  { key: "toolbar.linesTool", kind: { enum: ["trend", "ray", "extended", "hline", "hray", "vline", "channel"] }, default: "trend" },
  { key: "toolbar.positionsTool", kind: { enum: ["long", "short"] }, default: "long" },
  { key: "toolbar.notesTool", kind: { enum: ["text", "arrow", "note", "brush"] }, default: "text" },
  { key: "alerts.sound", kind: "bool", default: true },
  { key: "alerts.volume", kind: { int: { min: 0, max: 100 } }, default: 70 },
  { key: "hints.logLine", kind: "bool", default: true },
  { key: "updates.auto", kind: "bool", default: true },
  { key: LEGACY_IMPORTED, kind: "bool", default: false },
];

/** Every setting at its default. */
export const DEFAULTS: SettingTypes = {
  "appearance.theme": "dark",
  "appearance.language": "auto",
  "layout.watchlistVisible": true,
  "chart.magnet": false,
  "replay.qtyMode": "qty",
  "replay.resultsCollapsed": false,
  "alerts.sound": true,
  "alerts.volume": 70,
  "hints.logLine": true,
  "updates.auto": true,
  "toolbar.linesTool": "trend",
  "toolbar.positionsTool": "long",
  "toolbar.notesTool": "text",
};

/** The `localStorage` keys of 0.7 that are imported once and then removed. */
export const LEGACY_KEYS = [
  "sandchart.theme",
  "sandchart.lang",
  "sandchart.watchlist.visible",
  "sandchart.drawings.magnet",
  "sandchart.replay.qtyMode",
  "sandchart.replay.resultsCollapsed",
  "sandchart.updates.auto",
] as const;

/** Whether `value` fits `kind`, by the rules of `Kind::check` in Rust. */
export function fitsKind(kind: SettingKind, value: unknown): boolean {
  if (kind === "bool") return typeof value === "boolean";
  if (kind === "color") return typeof value === "string" && /^#[0-9A-F]{6}$/.test(value);
  if ("enum" in kind) return typeof value === "string" && kind.enum.includes(value);
  if ("int" in kind) return Number.isInteger(value) && (value as number) >= kind.int.min && (value as number) <= kind.int.max;
  // Characters, not UTF-16 units, as Rust counts them.
  return typeof value === "string" && [...value].length <= kind.text.maxLen;
}

/** `base` with the values of `raw` that are settings of the UI and fit their kind. */
export function withFitting(base: SettingTypes, raw: Record<string, unknown>): SettingTypes {
  const out: Record<string, SettingValue> = { ...base };
  for (const def of SETTINGS) {
    const v = raw[def.key];
    if (def.key in DEFAULTS && fitsKind(def.kind, v)) out[def.key] = v as SettingValue;
  }
  return out as unknown as SettingTypes;
}
