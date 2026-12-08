import { describe, expect, it } from "vitest";
import {
  ALERT_CODE,
  alertKey,
  cmdHeld,
  drawingKeyAction,
  keepsNativeMenu,
  latinKey,
  MAGNET_CODE,
  macContextClick,
  RULER_CODE,
  typeKey,
  type KeyLike,
  type TypedKey,
} from "./keys";
import { TOOLS } from "./registry";
import { CHART_TYPES } from "../types/registry";

const key = (code: string, mods: Partial<KeyLike> = {}): KeyLike => ({
  code,
  altKey: false,
  metaKey: false,
  ctrlKey: false,
  shiftKey: false,
  target: null,
  ...mods,
});

describe("drawingKeyAction", () => {
  it("picks tools with Alt and the physical key", () => {
    // On macOS ⌥T types "†": only the code says which key it was.
    expect(drawingKeyAction(key("KeyT", { altKey: true }), TOOLS)).toEqual({ tool: "trend" });
    expect(drawingKeyAction(key("KeyH", { altKey: true }), TOOLS)).toEqual({ tool: "hline" });
    expect(drawingKeyAction(key("KeyT"), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("KeyT", { altKey: true, metaKey: true }), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("KeyQ", { altKey: true }), TOOLS)).toBeNull();
  });

  it("picks the new tools, arms the ruler and toggles the magnet", () => {
    expect(drawingKeyAction(key("KeyB", { altKey: true }), TOOLS)).toEqual({ tool: "rect" });
    expect(drawingKeyAction(key("KeyF", { altKey: true }), TOOLS)).toEqual({ tool: "fib" });
    expect(drawingKeyAction(key("KeyP", { altKey: true }), TOOLS)).toEqual({ tool: "brush" });
    expect(drawingKeyAction(key("KeyR", { altKey: true }), TOOLS)).toEqual({ command: "ruler" });
    expect(drawingKeyAction(key("KeyM", { altKey: true }), TOOLS)).toEqual({ magnet: true });
    expect(drawingKeyAction(key("KeyM"), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("KeyR", { altKey: true, target: { tagName: "INPUT" } }), TOOLS)).toBeNull();
    // No tool takes the ruler's or the magnet's key.
    expect(TOOLS.map((t) => t.code)).not.toContain(RULER_CODE);
    expect(TOOLS.map((t) => t.code)).not.toContain(MAGNET_CODE);
    // Nor the chart's Alt keys: V (volume), C (copy image) and the digits (chart types).
    for (const code of ["KeyV", "KeyC", ...CHART_TYPES.map((ct) => ct.code)]) {
      expect(TOOLS.map((t) => t.code)).not.toContain(code);
    }
  });

  it("leaves Alt+A to the price alert", () => {
    expect(TOOLS.map((t) => t.code)).not.toContain(ALERT_CODE);
    expect(drawingKeyAction(key("KeyA", { altKey: true }), TOOLS)).toBeNull();
    expect(alertKey(key("KeyA", { altKey: true }))).toBe(true);
    expect(alertKey(key("KeyA"))).toBe(false);
    expect(alertKey(key("KeyA", { altKey: true, metaKey: true }))).toBe(false);
    expect(alertKey(key("KeyA", { altKey: true, target: { tagName: "TEXTAREA" } }))).toBe(false);
  });

  it("undoes and redoes with ⌘Z / ⇧⌘Z or Ctrl", () => {
    expect(drawingKeyAction(key("KeyZ", { metaKey: true }), TOOLS)).toEqual({ command: "undo" });
    expect(drawingKeyAction(key("KeyZ", { ctrlKey: true }), TOOLS)).toEqual({ command: "undo" });
    expect(drawingKeyAction(key("KeyZ", { metaKey: true, shiftKey: true }), TOOLS)).toEqual({ command: "redo" });
    expect(drawingKeyAction(key("KeyZ"), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("KeyZ", { metaKey: true, altKey: true }), TOOLS)).toBeNull();
  });

  it("deletes with Delete or Backspace and cancels with Esc", () => {
    expect(drawingKeyAction(key("Delete"), TOOLS)).toEqual({ command: "delete" });
    expect(drawingKeyAction(key("Backspace"), TOOLS)).toEqual({ command: "delete" });
    expect(drawingKeyAction(key("Backspace", { metaKey: true }), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("Escape"), TOOLS)).toEqual({ command: "cancel" });
  });

  it("picks the long, the short and the note, and edits a note's text with Enter", () => {
    expect(drawingKeyAction(key("KeyL", { altKey: true }), TOOLS)).toEqual({ tool: "long" });
    expect(drawingKeyAction(key("KeyS", { altKey: true }), TOOLS)).toEqual({ tool: "short" });
    expect(drawingKeyAction(key("KeyN", { altKey: true }), TOOLS)).toEqual({ tool: "note" });
    expect(drawingKeyAction(key("Enter"), TOOLS)).toEqual({ command: "edit" });
    expect(drawingKeyAction(key("NumpadEnter"), TOOLS)).toEqual({ command: "edit" });
    expect(drawingKeyAction(key("Enter", { metaKey: true }), TOOLS)).toBeNull();
    expect(drawingKeyAction(key("Enter", { target: { tagName: "TEXTAREA" } }), TOOLS)).toBeNull();
  });

  it("ignores keys typed into a field", () => {
    for (const target of [{ tagName: "INPUT" }, { tagName: "TEXTAREA" }, { tagName: "SELECT" }, { tagName: "DIV", isContentEditable: true }]) {
      expect(drawingKeyAction(key("Backspace", { target }), TOOLS)).toBeNull();
      expect(drawingKeyAction(key("KeyT", { altKey: true, target }), TOOLS)).toBeNull();
    }
    expect(drawingKeyAction(key("Backspace", { target: { tagName: "BUTTON" } }), TOOLS)).toEqual({ command: "delete" });
    // A checkbox takes no text: ⌘Z still undoes.
    const box = { tagName: "INPUT", type: "checkbox" };
    expect(drawingKeyAction(key("KeyZ", { metaKey: true, target: box }), TOOLS)).toEqual({ command: "undo" });
    expect(drawingKeyAction(key("KeyZ", { metaKey: true, target: { tagName: "INPUT", type: "text" } }), TOOLS)).toBeNull();
  });
});

describe("cmdHeld", () => {
  it("is ⌘ on macOS and Ctrl elsewhere", () => {
    // On macOS Ctrl+click is a right click, so Ctrl must not count as ⌘ there.
    expect(cmdHeld({ metaKey: true, ctrlKey: false }, true)).toBe(true);
    expect(cmdHeld({ metaKey: false, ctrlKey: true }, true)).toBe(false);
    expect(cmdHeld({ metaKey: false, ctrlKey: true }, false)).toBe(true);
    expect(cmdHeld({ metaKey: true, ctrlKey: false }, false)).toBe(false);
  });

  it("treats a macOS Ctrl+click with the main button as a right click", () => {
    expect(macContextClick({ ctrlKey: true, button: 0 }, true)).toBe(true);
    expect(macContextClick({ ctrlKey: false, button: 0 }, true)).toBe(false);
    expect(macContextClick({ ctrlKey: true, button: 0 }, false)).toBe(false);
  });
});

describe("keepsNativeMenu", () => {
  it("keeps the web view's menu in text fields, and everywhere in a dev build", () => {
    expect(keepsNativeMenu({ tagName: "TEXTAREA" }, false)).toBe(true);
    expect(keepsNativeMenu({ tagName: "INPUT", type: "text" }, false)).toBe(true);
    expect(keepsNativeMenu({ tagName: "CANVAS" }, false)).toBe(false);
    expect(keepsNativeMenu({ tagName: "INPUT", type: "checkbox" }, false)).toBe(false);
    expect(keepsNativeMenu({ tagName: "CANVAS" }, true)).toBe(true);
  });
});

const typed = (k: string, code: string, mods: Partial<TypedKey> = {}): TypedKey => ({ ...key(code), key: k, ...mods });

describe("latinKey", () => {
  it("takes a Latin letter or digit as typed, in any Latin layout", () => {
    expect(latinKey(typed("b", "KeyB"))).toBe("b");
    // AZERTY: the key at Q types "a"; Dvorak: the key at S types "o".
    expect(latinKey(typed("a", "KeyQ"))).toBe("a");
    expect(latinKey(typed("o", "KeyS"))).toBe("o");
    expect(latinKey(typed("5", "Digit5"))).toBe("5");
  });

  it("reads a non-Latin character by its physical key", () => {
    // Russian: Z, E, C type "я", "у", "с".
    expect(["я", "у", "с"].map((k, i) => latinKey(typed(k, ["KeyZ", "KeyE", "KeyC"][i]!)))).toEqual(["z", "e", "c"]);
    expect(latinKey(typed("Σ", "KeyS", { shiftKey: true }))).toBe("S");
    // Czech and French type letters on the digit row: the digit of the key.
    expect(latinKey(typed("ě", "Digit2"))).toBe("2");
    expect(latinKey(typed("é", "Digit2"))).toBe("2");
  });

  it("leaves other keys alone", () => {
    // Russian "ю" and "б" sit on the full stop and the comma.
    expect(latinKey(typed("ю", "Period"))).toBeNull();
    expect(latinKey(typed("б", "Comma"))).toBeNull();
    expect(latinKey(typed("!", "Digit1", { shiftKey: true }))).toBeNull();
    expect(latinKey(typed("Enter", "Enter"))).toBeNull();
    expect(latinKey(typed(".", "Period"))).toBeNull();
  });

  it("makes the case from Shift, never from Caps Lock", () => {
    expect(latinKey(typed("M", "KeyM", { shiftKey: true }))).toBe("M");
    // Caps Lock on: "M" without Shift is still a minute's m.
    expect(latinKey(typed("M", "KeyM"))).toBe("m");
    expect(latinKey(typed("Ь", "KeyM"))).toBe("m");
    expect(latinKey(typed("ь", "KeyM", { shiftKey: true }))).toBe("M");
  });
});

describe("typeKey", () => {
  it("opens the search on a letter and the timeframe window on a digit", () => {
    expect(typeKey(typed("b", "KeyB"))).toEqual({ search: "b" });
    expect(typeKey(typed("и", "KeyB"))).toEqual({ search: "b" });
    expect(typeKey(typed("1", "Digit1"))).toEqual({ interval: "1" });
  });

  it("takes a digit typed with Shift, as French AZERTY types digits", () => {
    expect(typeKey(typed("1", "Digit1", { shiftKey: true }))).toEqual({ interval: "1" });
    // Unshifted, AZERTY's digit row types "&", "é", '"': the "&" is not a digit.
    expect(typeKey(typed("&", "Digit1"))).toBeNull();
    // US Shift+1 types "!": nothing.
    expect(typeKey(typed("!", "Digit1", { shiftKey: true }))).toBeNull();
  });

  it("stays out of modifiers, text fields, repeats, the IME and handled keys", () => {
    for (const mod of ["metaKey", "ctrlKey", "altKey", "shiftKey"] as const) expect(typeKey(typed("b", "KeyB", { [mod]: true }))).toBeNull();
    // Shift+B in a replay opens a buy ticket; it never searches.
    expect(typeKey(typed("B", "KeyB", { shiftKey: true }))).toBeNull();
    expect(typeKey(typed("b", "KeyB", { target: { tagName: "INPUT", type: "text" } }))).toBeNull();
    expect(typeKey(typed("b", "KeyB", { target: { tagName: "TEXTAREA" } }))).toBeNull();
    expect(typeKey(typed("b", "KeyB", { repeat: true }))).toBeNull();
    expect(typeKey(typed("Process", "KeyB"))).toBeNull();
    expect(typeKey(typed("b", "KeyB", { defaultPrevented: true }))).toBeNull();
    expect(typeKey(typed(" ", "Space"))).toBeNull();
    expect(typeKey(typed("ArrowRight", "ArrowRight"))).toBeNull();
  });
});
