# Changelog

## 0.8.0 (unreleased)

### Added

- Drawing tools: ray (Alt+Y), extended line (Alt+E), horizontal ray (Alt+J), vertical line (Alt+I), parallel channel (Alt+K), text label (Alt+X) and arrow (Alt+U). See [Drawing tools](docs/drawings.md).
- The tools rail is grouped: each group shows the tool used last in it and opens a list of its tools.
- Alerts on horizontal rays and on either edge of a channel. See [Alerts](docs/alerts.md).
- A sound when an alert fires, with a switch and a volume in Settings → Chart → Alerts.
- `save_drawing` over MCP takes the new kinds; an agent's `replay_status` lists the owner's horizontal rays and channels.

### Upgrading

- 0.8 cannot be downgraded to 0.7: 0.7 refuses the database once 0.8 has opened it (migration 0008). Drawings of the new kinds are kept by any later version.
