/**
 * The app's settings as the UI knows them: every key with its kind and default. The table is a
 * copy of `sandchart_core::settings::SETTINGS`; `settings.test.ts` checks it against the fixture
 * the Rust test reads, so the two cannot drift.
 */

import { TIMEFRAME_CODES, type InstrumentId, type TimeframeCode } from "./backend/types";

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
  "appearance.candles": "mono" | "classic" | "safe";
  "layout.watchlistVisible": boolean;
  "chart.magnet": boolean;
  "chart.type": "candles" | "bars" | "line" | "area" | "heikin";
  "chart.heikinNoticeSeen": boolean;
  "chart.volumeMode": "overlay" | "pane" | "hidden";
  "chart.logScale": boolean;
  "chart.countdown": boolean;
  "chart.restoreLast": boolean;
  "chart.lastInstrument": string;
  "chart.lastTimeframe": TimeframeCode;
  "chart.typeToSearch": boolean;
  "chart.snapshotMark": boolean;
  "chart.snapshotAlerts": boolean;
  "chart.legendPrices": boolean;
  "chart.legendIndicatorValues": boolean;
  "replay.qtyMode": "qty" | "quote";
  "replay.resultsCollapsed": boolean;
  "replay.closedTradesShown": boolean;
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
  { key: "appearance.candles", kind: { enum: ["mono", "classic", "safe"] }, default: "mono" },
  { key: "layout.watchlistVisible", kind: "bool", default: true },
  { key: "chart.magnet", kind: "bool", default: false },
  { key: "chart.type", kind: { enum: ["candles", "bars", "line", "area", "heikin"] }, default: "candles" },
  { key: "chart.heikinNoticeSeen", kind: "bool", default: false },
  { key: "chart.volumeMode", kind: { enum: ["overlay", "pane", "hidden"] }, default: "overlay" },
  { key: "chart.logScale", kind: "bool", default: false },
  { key: "chart.countdown", kind: "bool", default: true },
  { key: "chart.restoreLast", kind: "bool", default: true },
  { key: "chart.lastInstrument", kind: { text: { maxLen: 80 } }, default: "" },
  { key: "chart.lastTimeframe", kind: { enum: TIMEFRAME_CODES }, default: "1h" },
  { key: "chart.typeToSearch", kind: "bool", default: true },
  { key: "chart.snapshotMark", kind: "bool", default: true },
  { key: "chart.snapshotAlerts", kind: "bool", default: false },
  { key: "chart.legendPrices", kind: "bool", default: true },
  { key: "chart.legendIndicatorValues", kind: "bool", default: true },
  { key: "replay.qtyMode", kind: { enum: ["qty", "quote"] }, default: "qty" },
  { key: "replay.resultsCollapsed", kind: "bool", default: false },
  { key: "replay.closedTradesShown", kind: "bool", default: true },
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
  "appearance.candles": "mono",
  "layout.watchlistVisible": true,
  "chart.magnet": false,
  "chart.type": "candles",
  "chart.heikinNoticeSeen": false,
  "chart.volumeMode": "overlay",
  "chart.logScale": false,
  "chart.countdown": true,
  "chart.restoreLast": true,
  "chart.lastInstrument": "",
  "chart.lastTimeframe": "1h",
  "chart.typeToSearch": true,
  "chart.snapshotMark": true,
  "chart.snapshotAlerts": false,
  "chart.legendPrices": true,
  "chart.legendIndicatorValues": true,
  "replay.qtyMode": "qty",
  "replay.resultsCollapsed": false,
  "replay.closedTradesShown": true,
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

/** The pair stored as "source/symbol" in `chart.lastInstrument`; null when there is none. */
export function parseLastInstrument(text: string): InstrumentId | null {
  const at = text.indexOf("/");
  return at > 0 && at < text.length - 1 ? { source: text.slice(0, at), symbol: text.slice(at + 1) } : null;
}
