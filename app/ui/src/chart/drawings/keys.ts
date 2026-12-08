import type { DrawingCommand } from "./layer";
import type { ToolId } from "./registry";

/** The parts of a KeyboardEvent the shortcuts read. */
export interface KeyLike {
  code: string;
  altKey: boolean;
  metaKey: boolean;
  ctrlKey: boolean;
  shiftKey: boolean;
  target: unknown;
}

export type DrawingKeyAction = { tool: ToolId } | { command: DrawingCommand } | { magnet: true };

/** macOS (and iOS): the command modifier is ⌘, and Ctrl+click is a right click. */
export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

/** The platform's command modifier is held on a pointer event: ⌘ on macOS, Ctrl elsewhere. */
export function cmdHeld(e: { metaKey: boolean; ctrlKey: boolean }, mac = isMac): boolean {
  return mac ? e.metaKey : e.ctrlKey;
}

/** A macOS Ctrl+click with the main button: the system makes it a right click (`contextmenu`). */
export function macContextClick(e: { ctrlKey: boolean; button: number }, mac = isMac): boolean {
  return mac && e.ctrlKey && e.button === 0;
}

/** Alt + these keys: the ruler (not a stored drawing, so not in the registry) and the magnet. */
export const RULER_CODE = "KeyR";
export const MAGNET_CODE = "KeyM";
/** Alt + this key sets a price alert at the crosshair price (not a drawing, so not in the registry). */
export const ALERT_CODE = "KeyA";

/** Alt+A outside a text field: a price alert at the crosshair price. */
export function alertKey(e: KeyLike): boolean {
  return e.altKey && !e.metaKey && !e.ctrlKey && !e.shiftKey && e.code === ALERT_CODE && !typing(e.target);
}

/** A key press as typed input reads it. */
export interface TypedKey extends KeyLike {
  key: string;
  repeat?: boolean;
  defaultPrevented?: boolean;
}

/**
 * The Latin letter or digit a key types in any layout: `key` when it is one (QWERTY, AZERTY,
 * QWERTZ, Dvorak), else for a non-ASCII character the letter or digit of the physical key
 * (Cyrillic, Greek and other layouts); null for anything else. A letter is lower case unless
 * Shift is held: Caps Lock does not count, so "1m" is never a month by accident.
 */
export function latinKey(e: Pick<TypedKey, "key" | "code" | "shiftKey">): string | null {
  let c: string | null = null;
  if (/^[A-Za-z0-9]$/.test(e.key)) c = e.key;
  else if ([...e.key].length === 1 && e.key.charCodeAt(0) > 127) {
    const m = /^(?:Key([A-Z])|Digit([0-9]))$/.exec(e.code);
    if (m) c = m[1] ?? m[2]!;
  }
  if (c === null) return null;
  return e.shiftKey ? c.toUpperCase() : c.toLowerCase();
}

/**
 * A plain letter or digit typed at the chart: a letter opens the pair search with it, a digit
 * the timeframe window. Not in a text field, with a modifier (Alt picks tools and chart types,
 * Shift trades in a replay), on a repeat, from an IME, or once something handled it. Shift is
 * let through for a digit it types: French AZERTY needs it on the digit row, and Shift with a
 * digit does nothing else.
 */
export function typeKey(e: TypedKey): { search: string } | { interval: string } | null {
  if (e.metaKey || e.ctrlKey || e.altKey || e.repeat || e.defaultPrevented) return null;
  if (e.shiftKey && !/^[0-9]$/.test(e.key)) return null;
  if (e.key === "Process" || typing(e.target)) return null;
  const c = latinKey(e);
  if (c === null) return null;
  return /[0-9]/.test(c) ? { interval: c } : { search: c };
}

/**
 * In a field that takes pair symbols or timeframes: a non-Latin letter or digit goes in as
 * `latinKey` says (by `insertText`, so ⌘Z still undoes it), and so does an m whose case came
 * from Caps Lock, the one letter whose case changes a timeframe. Any other case is kept as typed.
 * Not while an IME composes. Returns whether it replaced the key.
 */
export function typeLatin(e: KeyboardEvent, input: HTMLInputElement): boolean {
  if (e.isComposing || e.keyCode === 229 || e.metaKey || e.ctrlKey || e.altKey) return false;
  const c = latinKey(e);
  if (c === null || c === e.key || (c.toLowerCase() === e.key.toLowerCase() && c.toLowerCase() !== "m")) return false;
  e.preventDefault();
  if (!document.execCommand("insertText", false, c)) {
    input.setRangeText(c, input.selectionStart ?? input.value.length, input.selectionEnd ?? input.value.length, "end");
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
  return true;
}

/** Input types that take no typed text: a checkbox in a popover leaves ⌘Z to the chart. */
const NOT_TEXT = new Set(["checkbox", "radio", "button"]);

/** Focus is in a text field, where keys type instead. */
export function typing(target: unknown): boolean {
  if (typeof target !== "object" || target === null) return false;
  const el = target as { tagName?: string; type?: string; isContentEditable?: boolean };
  if (el.tagName === "INPUT") return !NOT_TEXT.has(el.type ?? "");
  return el.isContentEditable === true || el.tagName === "TEXTAREA" || el.tagName === "SELECT";
}

/**
 * The web view's own menu (Reload, Inspect Element) opens only in a text field, for copy and
 * paste, and anywhere in a dev build, for the inspector; elsewhere the app blocks it.
 */
export function keepsNativeMenu(target: unknown, dev: boolean = import.meta.env.DEV): boolean {
  return dev || typing(target);
}

/**
 * What a key press does to drawings: Alt + a tool's key picks the tool, Alt+R arms the
 * ruler, Alt+M toggles the magnet, ⌘Z / Ctrl+Z
 * undoes, with Shift redoes, Delete / Backspace removes the selection, Enter edits its
 * text, Esc cancels.
 * Keys are matched by `code` (the physical key): on macOS Alt changes the typed character.
 */
export function drawingKeyAction(e: KeyLike, tools: readonly { id: ToolId; code: string }[]): DrawingKeyAction | null {
  if (typing(e.target)) return null;
  const cmd = e.metaKey || e.ctrlKey;
  if (cmd && !e.altKey && e.code === "KeyZ") return { command: e.shiftKey ? "redo" : "undo" };
  if (cmd) return null;
  if (e.altKey) {
    if (e.code === RULER_CODE) return { command: "ruler" };
    if (e.code === MAGNET_CODE) return { magnet: true };
    const tool = tools.find((t) => t.code === e.code);
    return tool ? { tool: tool.id } : null;
  }
  if (e.code === "Delete" || e.code === "Backspace") return { command: "delete" };
  if (e.code === "Escape") return { command: "cancel" };
  if (e.code === "Enter" || e.code === "NumpadEnter") return { command: "edit" };
  return null;
}
