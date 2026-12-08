import { dark, light, type CandleStyle, type ChartTheme } from "./theme";

// Candle colour presets (ADR 0014). Monochrome stays the default; the two coloured ones meet
// the rules of `colorCheck.ts` in both themes. A coloured preset also colours a price's direction
// (the change in the legend and the watchlist, the ruler); P&L, the indicator palette, orders and
// alerts do not change with the preset.

export type CandlePreset = "mono" | "classic" | "safe";

export interface CandleColors {
  up: CandleStyle;
  down: CandleStyle;
}

/** The candles of a preset in each theme; the wick of a coloured candle is its outline. */
export const CANDLE_PRESETS: Record<CandlePreset, Record<ChartTheme["name"], CandleColors>> = {
  mono: {
    dark: { up: dark.upCandle, down: dark.downCandle },
    light: { up: light.upCandle, down: light.downCandle },
  },
  classic: {
    dark: {
      up: { body: "#2F7F62", border: "#56B683", wick: "#56B683" },
      down: { body: "#B34A44", border: "#F18169", wick: "#F18169" },
    },
    light: {
      up: { body: "#CFE9DC", border: "#1E8E5A", wick: "#1E8E5A" },
      down: { body: "#F6D3CF", border: "#D1493B", wick: "#D1493B" },
    },
  },
  // Blue filled and orange hollow: told apart with deuteranopia too.
  safe: {
    dark: {
      up: { body: "#2F68AE", border: "#6E9FD8", wick: "#6E9FD8" },
      down: { body: dark.bg, border: "#E39A3C", wick: "#E39A3C" },
    },
    light: {
      up: { body: "#173F7A", border: "#173F7A", wick: "#173F7A" },
      down: { body: light.bg, border: "#B8650F", wick: "#B8650F" },
    },
  },
};

/** Opacity of the volume bars of a coloured preset, in the outline colour of their candle. */
const COLOURED_VOLUME_OPACITY = 0.3;

/** `theme` with the candles of `preset`; with a coloured one the volume bars take the candle outlines. */
export function withCandles(theme: ChartTheme, preset: CandlePreset): ChartTheme {
  if (preset === "mono") return theme;
  const c = CANDLE_PRESETS[preset][theme.name];
  return {
    ...theme,
    upCandle: c.up,
    downCandle: c.down,
    volumeUp: c.up.border,
    volumeDown: c.down.border,
    volumeOpacity: COLOURED_VOLUME_OPACITY,
    rise: c.up.border,
    fall: c.down.border,
  };
}
