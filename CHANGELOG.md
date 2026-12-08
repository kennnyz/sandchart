# Changelog

## 0.8.0 (unreleased)

### Added

- Drawing tools: ray (Alt+Y), extended line (Alt+E), horizontal ray (Alt+J), vertical line (Alt+I), parallel channel (Alt+K), text label (Alt+X) and arrow (Alt+U). See [Drawing tools](docs/drawings.md).
- The tools rail is grouped: each group shows the tool used last in it and opens a list of its tools.
- Alerts on horizontal rays and on either edge of a channel. See [Alerts](docs/alerts.md).
- A sound when an alert fires, with a switch and a volume in Settings → Chart → Alerts.
- Sloped lines remember the price scale they are straight on. A line drawn on the log scale stays straight there and its alert fires at the line as drawn; on the other scale the line curves and the alert follows the curve. The style popover switches a line between **Linear** and **Log**. See [Lines on the log scale](docs/alerts.md#lines-on-the-log-scale).
- `save_drawing` over MCP takes the new kinds; an agent's `replay_status` lists the owner's horizontal rays and channels.

### Upgrading

- 0.8 cannot be downgraded to 0.7: 0.7 refuses the database once 0.8 has opened it (migration 0008). Drawings of the new kinds are kept by any later version.
- Trend lines and channels from before 0.8 stay linear: on the log scale they now bend, drawn where their alerts always were. The style popover makes one straight on the log scale with one click.
