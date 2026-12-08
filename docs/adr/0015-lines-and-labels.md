# ADR 0015: Lines, labels and the alerts they carry

Date: 2026-12-08. Status: accepted (owner decision, 2026-12-08). Builds on [ADR 0004](0004-drawing-tools.md), [ADR 0007](0007-alerts.md) and [ADR 0012](0012-settings-and-modules.md).

## Context

Release 0.8 adds a ray, an extended line, a horizontal ray, a vertical line, a parallel channel, a text label and an arrow. The drawing registry already lets a tool be one module, and a drawing body is JSON in `drawings.body`, so new kinds need no migration. Drawing alerts followed only `hline` and `trend`, and the list of line kinds was repeated in the core, the store, the engine and five places of the UI. The priorities stay reliability first, then speed and low resource use, then minimalism.

## Decision

1. **A ray and an extended line are tools, not kinds.** They create a `trend` body; the ray sets the extend flag on the side of its second point. Alerts, MCP and agent marks already understand those flags.
2. **New kinds** `hray`, `vline`, `channel`, `text` and `arrow` are variants of `DrawingBody` with core validation and shared fixtures. Anchors are time and price in ticks. A channel keeps its third point `c`; its width is the integer offset of `c` from the base line extended both ways (`channel_offset`). A text is 1 to 500 characters (Unicode scalar values, so Cyrillic gets the same room as Latin), at most 8 lines, with no control characters but line breaks. A build of the same schema skips a kind it does not know and keeps it; an older schema refuses the file as before.
3. **The toolbar has groups.** A tool names its group in the registry. A group shows its last-used tool and opens a list; the last-used tool of a group with more than one tool is a setting `toolbar.<group>Tool`, not shown in the settings window.
4. **One function decides what an alert can follow.** `Watch::of_drawing` returns one level or the two edges of a channel; the store and the engine ask it, the UI asks its TypeScript copy `watchOf`, checked on the same fixture. On a channel, `above` watches the upper edge, `below` the lower edge, `cross` both (the upper first). A horizontal ray is a line that starts at its anchor. A replay step's touch takes the same watch. An agent sees a horizontal ray or a channel only when every anchor, `c` included, is before the cut.
5. **The alert sound is ours.** A short WAV made by `scripts/make_alert_sound.py` plays in the webview, at most once in two seconds, under the settings `alerts.sound` and `alerts.volume`. The OS notification stays silent as before.
6. **A sloped line remembers its scale, and its alert follows the line as drawn.** `trend` and `channel` carry `log` (written only when true); a new line takes it from the chart's price scale. The level of a log line is the power of its anchors' ratio (ADR 0007, amendment), computed in Rust with `libm`; the UI's copy uses `Math.log` and `Math.exp` and may be a tick off. The chart draws every sloped line along its level (`tickLine`): a straight segment when the line's mode matches the scale, the timeframe is not 1M and the visible bars have no gap, else a polyline of at most one point per 2 px. A linear line on the log scale bends and a log line on the linear scale curves, and in all four cases the alert watches what is drawn. The style popover switches a line between **Linear** and **Log**; on the log scale a linear sloped line gets a one-time hint (`hints.logLine`) with that switch. An agent's lines stay linear: its marks have no such field, and old `.replay` files and their hash do not change.

## Alternatives considered

- **Ray and extended line as their own kinds.** More bodies and alert cases for no new behaviour.
- **A flat toolbar.** Fifteen tools do not fit a 640 px tall window.
- **Draw a straight line and warn that the alert follows the price.** The picture would keep lying on the log scale; the owner draws sloped lines there and sets alerts on them.
- **The same bits in Rust and in TypeScript** (a power from + - * / only, ported line for line, checked on a generated reference file). Only the engine decides when an alert fires, so a one-tick difference in the UI's label is not worth two hand-written series and their porting rules.
- **A channel width as a stored number.** The third point is what the user placed and moves; the offset is derived from it in one place.
- **The OS notification sound or a native audio crate.** Silent under Do Not Disturb, or new native dependencies.

## Consequences

- No migration. 0.8 still cannot be downgraded to 0.7 because of migration 0008 (ADR 0012).
- A new line kind that can carry an alert is one branch in `Watch::of_drawing` and its TypeScript copy, with cases in `alerts.json`.
- The sound depends on the webview's audio: on Linux GStreamer's `wavparse`.
- Lines drawn before 0.8 stay linear, so on the log scale they now bend where the alert always was. Nothing converts them silently; the hint offers it.
- Across a gap in the data and on 1M bars a sloped line has a kink: its level counts time, the screen counts bars.
- Dragging a line moves its anchors by the same pixels; a line whose mode differs from the scale changes its shape while it moves.
- A downgrade to an earlier 0.8 build drops `log` on the next save, and a log line's alert becomes linear.
