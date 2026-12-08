# ADR 0014: Chart types and candle colours

Date: 2026-12-08. Status: proposed. Amends decision 2 of [ADR 0002](0002-indicator-runtime.md) (wording only).

## Context

Until 0.8 the chart draws one kind of bar: monochrome candles. AGENTS.md says "Candles stay monochrome; colour only in numbers and in indicator series", and ADR 0002 decision 2 relies on it: a module takes a colour from an 8-slot palette, so it cannot pick colours that clash with a theme or with the monochrome candles.

Release 0.8 adds bars, line, area and Heikin Ashi, and lets the user choose candle colours. Two things can go wrong. A display transform such as Heikin Ashi can leak synthetic prices into alerts, replay fills, drawings and the ruler. A coloured candle body can hide an indicator line, an order line or an alert line of a similar colour.

## Decision

1. **A chart type is a display transform.** The engine, the IPC contract and every stored price stay on real candles in integer ticks. A type may derive a display series in the UI (floats in tick units). That series is used for bar geometry, autoscale and the placement of marks drawn above or below a bar, and for nothing else. The last-price line and label, the legend, the magnet, the ruler, drawings, alerts, replay prices, indicators and images read the real series.
2. **Chart types live in a registry** (`app/ui/src/chart/types/registry.ts`). A type declares an optional derive step, what autoscale and the magnet read (whole bars or closes), and two paint functions: one for bars of 2 px and wider, one for the dense column path. A type whose bars do not map one to one to candles (Renko, range bars) is out of scope and needs its own ADR.
3. **A synthetic type names itself** in the legend subtitle, and so in every exported image.
4. **Candles are monochrome by default.** The user may pick a built-in colour preset (`app/ui/src/chart/candleColors.ts`); custom colours come later under the same rules. The indicator palette and the role colours (order, alert, up, down) do not change with that choice. In a coloured preset the volume bars take the outline colour of their candle. A price's direction (the change in the legend and in the watchlist, the ruler) takes the outline colours too, so a colour-blind preset holds across the screen; P&L and errors keep the up and down number colours.
5. **Candle colours follow two measurable rules**, checked per app theme (`app/ui/src/chart/colorCheck.ts`):
   - outline and wick contrast against the chart ground is at least 3:1 (WCAG 2, graphical objects);
   - a body is hollow, or its fill differs from every palette slot and from the order, alert, up, down and muted colours by at least 0.15 (Euclidean distance in OKLab).

   Built-in coloured presets must pass both rules; a unit test enforces it. The monochrome preset is exempt from the second rule: its bodies are neutral greys and differ from coloured lines by chroma. Custom colours that fail will get a warning and still be allowed, except an outline below 1.5:1, which is refused.
6. **ADR 0002 decision 2 now reads:** a module "cannot pick colours that clash with a theme". The guarantee against clashing with candles moves to rule 5 above.
7. AGENTS.md and README say "monochrome by default" in place of "stay monochrome".

## Consequences

- Adding a one-to-one chart type is one file and one registry line.
- Heikin Ashi costs one O(n) pass after a load or a prepend and O(1) per live update; nothing crosses IPC.
- With Heikin Ashi the last-price label does not sit on the edge of the last drawn body, and the magnet can snap to a price that is not on a drawn candle. Both are intended, and the user is told once.
- Changing the palette or a theme ground means running the preset test again; a preset that fails is retuned in the same change.
- Outlines may equal a role colour (the classic preset uses the up and down number colours). A 1 px outline does not hide a line.

## Alternatives considered

- **Keep candles strictly monochrome.** Simplest, and rejected: it leaves no colour-blind-safe option with a hue cue and no familiar scheme.
- **A separate indicator palette per candle preset.** Rejected: six palettes to maintain, saved indicators change colour when the candle preset changes, and custom colours still need rules.
- **Compute Heikin Ashi in the engine.** Rejected: fractional values break the integer-tick rule and every consumer would have to know which series it holds.
