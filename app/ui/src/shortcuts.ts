import { ALERT_CODE, isMac, MAGNET_CODE, RULER_CODE, typing, type KeyLike } from "./chart/drawings/keys";
import { TOOLS } from "./chart/drawings/registry";
import { CHART_TYPES, type ChartTypeId } from "./chart/types/registry";
import { t } from "./i18n";
import { altShortcutLabel, deleteKeyLabel, enterKeyLabel, shortcutLabel } from "./labels";
import { REPLAY_KEYS } from "./state/replay";

export interface ShortcutRow {
  keys: string;
  label: string;
}

export interface ShortcutSection {
  id: string;
  title: string;
  rows: ShortcutRow[];
}

/** "KeyT" -> "T". */
const letter = (code: string) => code.replace(/^Key/, "");
const cmd = isMac ? "⌘" : "Ctrl";

/**
 * Every keyboard shortcut of the app, in the UI language, built from the places that define
 * them (the tool registry, the drawing, alert and replay keys), so the list cannot fall behind.
 */
export function shortcutSections(typeToSearch = true): ShortcutSection[] {
  return [
    {
      id: "general",
      title: t("shortcuts.general"),
      rows: [
        { keys: shortcutLabel("K"), label: t("shortcuts.search") },
        ...(typeToSearch
          ? [
              { keys: "A–Z", label: t("shortcuts.typeSearch") },
              { keys: "0–9", label: t("shortcuts.typeTimeframe") },
            ]
          : []),
        { keys: shortcutLabel(","), label: t("settings.title") },
        { keys: "?", label: t("shortcuts.help") },
      ],
    },
    {
      id: "chart",
      title: t("shortcuts.chart"),
      rows: [
        ...CHART_TYPES.map((ct) => ({ keys: altShortcutLabel(ct.code.replace(/^Digit/, "")), label: t(ct.labelKey) })),
        { keys: altShortcutLabel("V"), label: t("shortcuts.volume") },
        { keys: altShortcutLabel("C"), label: t("shortcuts.copyImage") },
      ],
    },
    {
      id: "tools",
      title: t("shortcuts.tools"),
      rows: [
        ...TOOLS.map((tool) => ({ keys: altShortcutLabel(letter(tool.code)), label: t(tool.labelKey) })),
        { keys: altShortcutLabel(letter(RULER_CODE)), label: t("tools.ruler") },
        { keys: altShortcutLabel(letter(MAGNET_CODE)), label: t("tools.magnet") },
      ],
    },
    {
      id: "drawings",
      title: t("shortcuts.drawings"),
      rows: [
        { keys: shortcutLabel("Z"), label: t("shortcuts.undo") },
        { keys: isMac ? "⇧⌘Z" : "Ctrl Shift Z", label: t("shortcuts.redo") },
        { keys: deleteKeyLabel(), label: t("shortcuts.delete") },
        { keys: enterKeyLabel(), label: t("shortcuts.edit") },
        { keys: "Esc", label: t("shortcuts.cancel") },
        { keys: cmd, label: t("shortcuts.snap") },
        { keys: "⇧", label: t("shortcuts.horizontal") },
      ],
    },
    {
      id: "replay",
      title: t("shortcuts.replay"),
      rows: [
        { keys: REPLAY_KEYS.step, label: t("replay.step") },
        { keys: REPLAY_KEYS.play, label: `${t("replay.play")} / ${t("replay.pause")}` },
        { keys: REPLAY_KEYS.buy, label: t("replay.buy") },
        { keys: REPLAY_KEYS.sell, label: t("replay.sell") },
        { keys: REPLAY_KEYS.close, label: t("replay.closeTrade") },
      ],
    },
    {
      id: "alerts",
      title: t("shortcuts.alerts"),
      rows: [{ keys: altShortcutLabel(letter(ALERT_CODE)), label: t("shortcuts.priceAlert") }],
    },
  ];
}

/** Alt and a digit outside a text field: the chart type of that digit. */
export function chartTypeKey(e: KeyLike): ChartTypeId | null {
  if (!e.altKey || e.metaKey || e.ctrlKey || e.shiftKey || typing(e.target)) return null;
  return CHART_TYPES.find((ct) => ct.code === e.code)?.id ?? null;
}

/** Alt+V outside a text field moves the volume to its next place (by the physical key). */
export function volumeKey(e: KeyLike): boolean {
  return e.code === "KeyV" && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && !typing(e.target);
}

/** Alt+C outside a text field copies an image of the chart (by the physical key). */
export function copyImageKey(e: KeyLike): boolean {
  return e.code === "KeyC" && e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && !typing(e.target);
}

/** ⌘, on macOS and Ctrl+, elsewhere opens the settings, also from a text field. */
export function settingsKey(e: KeyLike): boolean {
  return e.code === "Comma" && (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey;
}

/** "?" (Shift and the / key, by the physical key) outside a text field opens the list. */
export function helpKey(e: KeyLike): boolean {
  return e.code === "Slash" && e.shiftKey && !e.altKey && !e.metaKey && !e.ctrlKey && !typing(e.target);
}
