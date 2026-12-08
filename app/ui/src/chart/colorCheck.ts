import type { CandleStyle, ChartTheme } from "./theme";

// Measurable rules for candle colours (ADR 0014): an outline readable on the chart ground,
// and a filled body apart from every coloured line the app draws over it.

/** WCAG 2 contrast for graphical objects. */
export const MIN_OUTLINE_CONTRAST = 3;
/** OKLab distance a filled body keeps from each line colour. */
export const MIN_BODY_DELTA_E = 0.15;

function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function linear(c: number): number {
  const v = c / 255;
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const [r, g, b] = rgb(hex).map(linear) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG 2 contrast ratio of two `#RRGGBB` colours, 1..21. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

function oklab(hex: string): [number, number, number] {
  const [r, g, b] = rgb(hex).map(linear) as [number, number, number];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

/** Euclidean distance of two `#RRGGBB` colours in OKLab. */
export function deltaE(a: string, b: string): number {
  const [l1, a1, b1] = oklab(a);
  const [l2, a2, b2] = oklab(b);
  return Math.hypot(l1 - l2, a1 - a2, b1 - b2);
}

export interface CandleIssue {
  side: "up" | "down";
  /** `outline`: the border or the wick is too faint; `body`: the fill is close to a line colour. */
  part: "outline" | "body";
  value: number;
  /** For `body`: the nearest line colour, as `slot <n>` or a theme field name. */
  near?: string;
}

/** The line colours of `theme` a filled body must stay apart from. */
function lineColours(theme: ChartTheme): [string, string][] {
  return [
    ...theme.indicatorPalette.map((c, i): [string, string] => [`slot ${i}`, c]),
    ["order", theme.order],
    ["alert", theme.alert],
    ["up", theme.up],
    ["down", theme.down],
    ["muted", theme.muted],
  ];
}

/** What breaks the rules in `up` and `down` on `theme`'s ground; empty when nothing does. */
export function checkCandles(colors: { up: CandleStyle; down: CandleStyle }, theme: ChartTheme): CandleIssue[] {
  const issues: CandleIssue[] = [];
  for (const side of ["up", "down"] as const) {
    const c = colors[side];
    const faint = Math.min(contrast(c.border, theme.bg), contrast(c.wick, theme.bg));
    if (faint < MIN_OUTLINE_CONTRAST) issues.push({ side, part: "outline", value: faint });
    // A hollow body is the chart ground: nothing to hide a line in.
    if (c.body.toUpperCase() === theme.bg.toUpperCase()) continue;
    let near = "";
    let min = Infinity;
    for (const [name, line] of lineColours(theme)) {
      const d = deltaE(c.body, line);
      if (d < min) [near, min] = [name, d];
    }
    if (min < MIN_BODY_DELTA_E) issues.push({ side, part: "body", value: min, near });
  }
  return issues;
}
