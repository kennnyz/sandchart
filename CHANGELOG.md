# Changelog

## 0.8.2 (2026-12-23)

### Fixed

- Linux: the AppImage no longer crashes to an empty window on the first click. It now carries the GStreamer plugins the alert sound needs, so the file is larger. The AppImages of 0.8.0 and 0.8.1 may crash before they can update themselves: download the new one from the release page. Thanks to @CryptoMiron for the report and the diagnosis ([#31](https://github.com/kennnyz/sandchart/issues/31)).

### Security

- wasmtime, which runs the indicators, is updated to 51.0.2 for RUSTSEC-2026-0691, 0692 and 0693.

## 0.8.1 (2026-12-10)

### Added

- Replay: a «Trades» button in the replay bar hides the closed trades on the chart and shows them again; the open trade and the results stay. The choice is remembered.

### Changed

- Ruler: Shift+drag and Shift+click measure over drawings too, locked ones included (a locked zone no longer blocks the ruler). Shift on a handle of a drawing that can move still keeps it level.
- Price axis: tags of drawings, alerts, orders and agent levels no longer cover each other or the last-price label; crowded ones stack above and below it, as in TradingView.
- Replay: a chart above the update interval (1D while stepping 5m) shows the cached candles of its timeframe from before the replay's history, so it no longer starts a few days before the start. They all close before the start; trades still play on the update interval's candles.

## 0.8.0 (2026-12-08)

### Added

- Settings window with Appearance, Chart, Modules, Data and network, Shortcuts and About; opens with the gear or Cmd/Ctrl+comma. Preferences are stored in the database; ones saved by 0.7 are imported once.
- Network modules: each part of the app that goes online (Binance data, update check) lists its hosts and can be turned off in Settings → Modules. A module that is off makes no requests, its alerts pause, and its cached candles can be cleared. See [ADR 0012](docs/adr/0012-settings-and-modules.md).
- Chart types: candles, bars, line, area and Heikin Ashi (Alt+1..5). On Heikin Ashi the last price, legend, crosshair, ruler, magnet, alerts and replay orders keep real prices.
- Candle colour presets: monochrome (default), green and red, blue and orange.
- Volume over the price, in its own pane, or hidden; Alt+V hides and shows it.
- Built-in indicators: VWAP with deviation bands (anchored to the UTC day, week, month or year), ATR (optionally in percent of the price), Stochastic (slow, 14/3/3, with 80/20 levels) and a moving average of volume drawn over the volume bars. RSI shows levels at 70 and 30. See [Built-in indicators](docs/indicators.md#built-in-indicators).
- The last pair, timeframe, log scale and chart type are restored on start.
- Chart menu on right click, and a countdown to the candle close under the last price.
- The legend's candle prices and indicator values can each be hidden in the chart menu or Settings → Chart; chart images follow. In Russian the legend writes «Откр» and «Закр» instead of «О» and «З».
- Chart image: save to a file or copy to the clipboard with the camera button, Alt+C or the chart menu.
- Typing at the chart: a letter opens pair search, a digit opens a timeframe window (`15`, `4h`, `1D`); can be turned off in Settings.
- Drawing tools: ray (Alt+Y), extended line (Alt+E), horizontal ray (Alt+J), vertical line (Alt+I), parallel channel (Alt+K), text label (Alt+X) and arrow (Alt+U). See [Drawing tools](docs/drawings.md).
- The tools rail is grouped: each group shows the tool used last in it and opens a list of its tools.
- Alerts on horizontal rays and on either edge of a channel. See [Alerts](docs/alerts.md).
- A sound when an alert fires, with a switch and a volume in Settings → Chart → Alerts.
- Sloped lines remember the price scale they are straight on. A line drawn on the log scale stays straight there and its alert fires at the line as drawn; on the other scale the line curves and the alert follows the curve. The style popover switches a line between **Linear** and **Log**. See [Lines on the log scale](docs/alerts.md#lines-on-the-log-scale).
- `save_drawing` over MCP takes the new kinds; an agent's `replay_status` lists the owner's horizontal rays and channels.
- A 0–100 % size slider in the replay order ticket sets the size as a share of what the free funds buy, or of the position for a reduce.

### Fixed

- Live charts reconnect within seconds after the network returns (a VPN that drops, for example), instead of staying frozen until the timeframe is switched.
- Replay on a higher timeframe no longer shows the oldest bar as whole when the loaded candles start inside it: that bar is left out instead of showing a wrong open, range and volume.
- When the exchange changes a pair's price or quantity step, the pair's cached candles are deleted and loaded again, instead of mixing old and new ticks in one chart. Drawings and alerts are kept.
- A `.replay` file of a 3d session opens again: Binance counts each pair's 3-day candles from that pair's first day, not from 1970, and the file reader now accepts that grid.
- Replay order ticket: a size above the free funds (or, for a reduce, above the position) is marked with the reason and cannot be placed, and an order the engine refuses says why inside the ticket.

### Security

- wasmtime 51.0.1 and serde_json 1.0.157 for the RustSec advisories published in December.

### Install

- macOS: `install.sh` installs the latest release with one command and skips the Gatekeeper warning. See the README.

### Upgrading

- 0.8 cannot be downgraded to 0.7: 0.7 refuses the database once 0.8 has opened it (migration 0008). Drawings of the new kinds are kept by any later version.
- Trend lines and channels from before 0.8 stay linear: on the log scale they now bend, drawn where their alerts always were. The style popover makes one straight on the log scale with one click.
