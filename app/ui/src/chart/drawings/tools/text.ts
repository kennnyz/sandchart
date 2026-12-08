import { Type } from "lucide-react";
import type { DrawingBody } from "../../../backend/types";
import { SANS_FAMILY } from "../../theme";
import { boxesOverlap } from "../geometry";
import { pill } from "../label";
import type { ToolDef } from "../registry";

type Text = Extract<DrawingBody, { kind: "text" }>;

/** Longest label in characters, and most lines (the engine's limits). */
export const TEXT_MAX_CHARS = 500;
export const TEXT_MAX_LINES = 8;
/** Font size in CSS px of each `size`: small, medium, large. */
export const TEXT_FONT_PX = [11, 13, 16] as const;
const PAD = 6;
const LINE = 1.3;
/** Widest line of a label in CSS px; a longer one wraps. */
export const TEXT_MAX_WIDTH = 320;

/**
 * `lines` wrapped to `max` px as `width` measures them: at spaces, and inside a word only when
 * the word alone is wider. Leading spaces of a wrapped line are dropped.
 */
export function wrapText(lines: readonly string[], max: number, width: (s: string) => number): string[] {
  const out: string[] = [];
  for (const line of lines) {
    let cur = "";
    for (const word of line.split(/(?<= )/)) {
      if (width(cur + word.trimEnd()) <= max) {
        cur += word;
        continue;
      }
      if (cur.trim() !== "") out.push(cur.trimEnd());
      cur = "";
      for (const ch of word.trimStart()) {
        if (cur !== "" && width(cur + ch) > max && ch !== " ") {
          out.push(cur.trimEnd());
          cur = "";
        }
        cur += ch;
      }
    }
    out.push(cur.trimEnd());
  }
  return out;
}

/**
 * `text` as the engine takes it: Windows line breaks as plain ones, other control
 * characters as spaces, at most 8 lines and 500 characters.
 */
export function clampLabelText(text: string): string {
  const clean = text.replace(/\r\n?/g, "\n").replace(/[^\P{Cc}\n]/gu, " ");
  return [...clean.split("\n").slice(0, TEXT_MAX_LINES).join("\n")].slice(0, TEXT_MAX_CHARS).join("");
}

interface TextGeom {
  /** The label's top-left corner: the anchor. */
  x: number;
  y: number;
  /** The text's own lines, and as painted: wrapped to {@link TEXT_MAX_WIDTH}. */
  source: string[];
  lines: string[];
  px: number;
  /** Size of the pill, measured on the first paint (estimated until then). */
  w: number;
  h: number;
  measured: boolean;
}

/** Sets the pill's size from the painted lines. */
function size(g: TextGeom, width: (s: string) => number): void {
  g.w = Math.max(g.px * 0.6, ...g.lines.map(width)) + 2 * PAD;
  g.h = g.lines.length * g.px * LINE + 2 * PAD - (LINE - 1) * g.px;
}

/** A label of a few lines at a point, on a pill in the drawing's colour. */
export const textTool: ToolDef<Text, TextGeom> = {
  id: "text",
  kind: "text",
  group: "notes",
  labelKey: "tools.text",
  icon: Type,
  code: "KeyX",
  placement: { clicks: 1 },
  style: { width: false, dash: false },

  create(points) {
    const a = points[0]!;
    return { kind: "text", a: { t: a.t, p: a.p }, text: "", size: 1 };
  },

  timeSpan(body) {
    return [body.a.t, body.a.t];
  },

  layout(body, c) {
    const px = TEXT_FONT_PX[body.size] ?? TEXT_FONT_PX[1];
    const source = body.text.split("\n");
    if (source.length > 1 && source[source.length - 1] === "") source.pop();
    // Estimated until the first paint measures the text.
    const estimate = (s: string) => [...s].length * px * 0.6;
    const lines = wrapText(source, TEXT_MAX_WIDTH, estimate);
    const g: TextGeom = { x: c.x(body.a.t), y: c.y(body.a.p), source, lines, px, w: 0, h: 0, measured: false };
    size(g, estimate);
    return g;
  },

  paint(ctx, g, look) {
    ctx.font = `${g.px}px ${SANS_FAMILY}`;
    if (!g.measured) {
      const width = (s: string) => ctx.measureText(s).width;
      g.lines = wrapText(g.source, TEXT_MAX_WIDTH, width);
      size(g, width);
      g.measured = true;
    }
    pill(ctx, g.x, g.y, g.w, g.h, look.theme);
    ctx.fillStyle = look.color;
    ctx.textAlign = "left";
    ctx.textBaseline = "top";
    g.lines.forEach((l, i) => ctx.fillText(l, g.x + PAD, g.y + PAD + i * g.px * LINE));
  },

  hitTest(g, x, y, tol) {
    return x >= g.x - tol && x <= g.x + g.w + tol && y >= g.y - tol && y <= g.y + g.h + tol;
  },

  touches(g, box) {
    return boxesOverlap(g.x, g.y, g.x + g.w, g.y + g.h, box);
  },

  /** None: a label moves by its body. */
  handles() {
    return [];
  },

  moveBy(body, m) {
    return { ...body, a: m.anchor(body.a) };
  },

  moveHandle(body) {
    return body;
  },

  text: {
    get: (body) => body.text,
    set: (body, text) => ({ ...body, text }),
    at: (g) => ({ x: g.x, y: g.y + g.h }),
    max: TEXT_MAX_CHARS,
    count: (text) => [...text].length,
    counterKey: "text.chars",
    limit: clampLabelText,
    titleKey: "text.title",
    placeholderKey: "text.placeholder",
    styled: true,
  },
};
