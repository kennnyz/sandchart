# ADR 0015: Lines, labels and the alerts they carry

Date: 2026-12-08. Status: proposed. Builds on [ADR 0004](0004-drawing-tools.md), [ADR 0007](0007-alerts.md) and [ADR 0012](0012-settings-and-modules.md).

## Context

Release 0.8 adds a ray, an extended line, a horizontal ray, a vertical line, a parallel channel, a text label and an arrow. The drawing registry already lets a tool be one module, and a drawing body is JSON in `drawings.body`, so new kinds need no migration. Drawing alerts followed only `hline` and `trend`, and the list of line kinds was repeated in the core, the store, the engine and five places of the UI. The priorities stay reliability first, then speed and low resource use, then minimalism.

## Decision

1. **A ray and an extended line are tools, not kinds.** They create a `trend` body; the ray sets the extend flag on the side of its second point. Alerts, MCP and agent marks already understand those flags.
2. **New kinds** `hray`, `vline`, `channel`, `text` and `arrow` are variants of `DrawingBody` with core validation and shared fixtures. Anchors are time and price in ticks. A channel keeps its third point `c`; its width is the integer offset of `c` from the base line extended both ways (`channel_offset`). A text is 1 to 500 bytes, at most 8 lines, with no control characters but line breaks. A build of the same schema skips a kind it does not know and keeps it; an older schema refuses the file as before.
3. **The toolbar has groups.** A tool names its group in the registry. A group shows its last-used tool and opens a list; the last-used tool of a group with more than one tool is a setting `toolbar.<group>Tool`, not shown in the settings window.
4. **One function decides what an alert can follow.** `Watch::of_drawing` returns one level or the two edges of a channel; the store and the engine ask it, the UI asks its TypeScript copy `watchOf`, checked on the same fixture. On a channel, `above` watches the upper edge, `below` the lower edge, `cross` both (the upper first). A horizontal ray is a line that starts at its anchor. A replay step's touch takes the same watch. An agent sees a horizontal ray or a channel only when every anchor, `c` included, is before the cut.
5. **The alert sound is ours.** A short WAV made by `scripts/make_alert_sound.py` plays in the webview, at most once in two seconds, under the settings `alerts.sound` and `alerts.volume`. The OS notification stays silent as before.

## Alternatives considered

- **Ray and extended line as their own kinds.** More bodies and alert cases for no new behaviour.
- **A flat toolbar.** Fifteen tools do not fit a 640 px tall window.
- **A channel width as a stored number.** The third point is what the user placed and moves; the offset is derived from it in one place.
- **The OS notification sound or a native audio crate.** Silent under Do Not Disturb, or new native dependencies.

## Consequences

- No migration. 0.8 still cannot be downgraded to 0.7 because of migration 0008 (ADR 0012).
- A new line kind that can carry an alert is one branch in `Watch::of_drawing` and its TypeScript copy, with cases in `alerts.json`.
- The sound depends on the webview's audio: on Linux GStreamer's `wavparse`.
