# MCP server

`sandchart-mcp` lets an AI agent work with your Sandchart charts through the [Model Context Protocol](https://modelcontextprotocol.io): read candles, run indicators, read and draw lines and positions, check how a position played out, read the results of a `.replay` file, and set alerts. It is a small program next to the app that your agent (Claude Code, Claude Desktop, Cursor or any other MCP client) starts and talks to over stdin and stdout. It opens the same local database as the app, so whatever the agent draws appears on your chart, and the other way round.

No tool places an order. There are no exchange keys anywhere, and nothing about you or your charts leaves the machine.

- [Install](#install)
- [Set up your agent](#set-up-your-agent)
- [Numbers, prices and times](#numbers-prices-and-times)
- [Tools](#tools)
- [Limits](#limits)
- [Agent replay mode](#agent-replay-mode)
- [Working next to the app](#working-next-to-the-app)
- [Privacy](#privacy)
- [Troubleshooting](#troubleshooting)

## Install

Download the archive for your system from the [Releases](../../../releases) page, `sandchart-mcp-<target>.tar.gz` (`.zip` on Windows), check it against `SHA256SUMS`, unpack it and put `sandchart-mcp` on your `PATH`:

| System | Archive |
| --- | --- |
| macOS, Apple silicon | `sandchart-mcp-aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `sandchart-mcp-x86_64-apple-darwin.tar.gz` |
| Windows | `sandchart-mcp-x86_64-pc-windows-msvc.zip` |
| Linux | `sandchart-mcp-x86_64-unknown-linux-gnu.tar.gz` |

On macOS the binary is not signed; remove the quarantine flag once with `xattr -d com.apple.quarantine sandchart-mcp`.

Or build it from a clone (Rust stable and the `wasm32-wasip2` target, see `AGENTS.md`):

```sh
cargo build --manifest-path indicators/Cargo.toml --target wasm32-wasip2 --release --locked
cargo install --locked --path crates/mcp
```

`sandchart-mcp --version` prints the version. Use the same version as your app: an older server refuses a database a newer app has upgraded, and a newer server never upgrades the database of an older app (that app could then no longer open it); it asks you to update the app first. On a machine where the app has never run, the server sets up a new database itself.

## Set up your agent

The server needs no arguments. It finds the app's data folder by itself (the same one the app uses); `--data-dir <folder>` points it at another one.

**Claude Code:**

```sh
claude mcp add sandchart -- sandchart-mcp
```

**Claude Desktop** (`claude_desktop_config.json`) and **Cursor** (`~/.cursor/mcp.json` or `.cursor/mcp.json` in a project) take the same block:

```json
{
  "mcpServers": {
    "sandchart": {
      "command": "sandchart-mcp"
    }
  }
}
```

If the client does not find the program, give the full path as `command`, for example `/usr/local/bin/sandchart-mcp` or `C:\\Tools\\sandchart-mcp.exe`.

Then ask in plain words, for example: "Show me the 4h RSI of ETHUSDT for the last ten bars", "Draw a horizontal line at the last swing low of BTCUSDT on the daily chart and alert me when the price crosses it", or "Read ~/Desktop/BTCUSDT-1h.replay and tell me my win rate".

## Numbers, prices and times

- **Prices are integers counted in ticks**, as everywhere in Sandchart. A pair's `priceScale` is the number of decimal places of one tick: on BTCUSDT (`priceScale` 2) the price 61443.01 is `6144301`. Inputs take ticks plus the `priceScale` they are written at, which must be the pair's (from `search_instruments`); another scale is refused (`priceScale must be 2, the price scale of binance/BTCUSDT ...`), because it almost always means every price is 10 or 100 times off. Outputs give the ticks and, next to them, the same price as a decimal string (`price` and `priceDecimal`), so an agent never has to do float arithmetic on money.
- **Volumes** use the pair's `qtyScale` the same way.
- **Times** are Unix milliseconds, UTC. A candle's `time` is its open time.
- **Timeframes** are `1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1d 3d 1w 1M`.
- **`source`** defaults to `binance`, the only exchange in this version. Symbols are matched without regard to case (`btcusdt` finds `BTCUSDT`).
- Field names are camelCase. An unknown field, such as a misspelt `lastN`, is an error, never ignored.
- A tool that cannot do what was asked returns an error result whose text says why (`limit must be 1 to 5000, not 5001`, `a long position needs stop < entry < take`), so the agent can fix the call.

## Tools

Every tool returns one JSON object, as structured content and as the same JSON in text.

### search_instruments

Finds pairs by symbol. The first call after the server starts refreshes the pair list from the exchange; if that fails, the cached list answers with a `warning`.

| Input | |
| --- | --- |
| `query` | Part of a symbol, e.g. `"BTC"`. |
| `limit` | 1 to 50, default 20. |

```json
{ "query": "btcusdt", "limit": 2 }
```

```json
{ "instruments": [
  { "source": "binance", "symbol": "BTCUSDT", "base": "BTC", "quote": "USDT", "priceScale": 2, "qtyScale": 5 },
  { "source": "binance", "symbol": "WBTCUSDT", "base": "WBTC", "quote": "USDT", "priceScale": 2, "qtyScale": 5 }
] }
```

### get_candles

Candles, oldest first, from the local cache; candles that are missing are fetched from the exchange and cached, like the chart does when you scroll. Without `before`, the newest page is always asked for again (one request), so the last candle, which may still be forming, is as it is now.

| Input | |
| --- | --- |
| `source`, `symbol`, `timeframe` | The pair and timeframe. |
| `limit` | 1 to 5000, default 500. |
| `before` | Only candles that open before this time (ms); default up to now. |

```json
{ "symbol": "BTCUSDT", "timeframe": "1h", "limit": 2 }
```

```json
{
  "instrument": { "source": "binance", "symbol": "BTCUSDT", "base": "BTC", "quote": "USDT", "priceScale": 2, "qtyScale": 5 },
  "timeframe": "1h",
  "candles": [
    { "time": 1795762800000, "open": "61500.10", "high": "61800.00", "low": "61450.00", "close": "61777.35",
      "volume": "512.34000", "ticks": [6150010, 6180000, 6145000, 6177735, 51234000] },
    { "time": 1795766400000, "open": "61791.77", "high": "61900.00", "low": "61700.00", "close": "61850.00",
      "volume": "98.10000", "ticks": [6179177, 6190000, 6170000, 6185000, 9810000] }
  ],
  "atHistoryStart": false,
  "warning": null
}
```

`ticks` is `[open, high, low, close, volume]` in ticks. `atHistoryStart` is true when nothing older exists. `warning` is set when the exchange could not be reached and the cache answered.

### list_indicators

The built-in indicators and the ones installed in the app, with their parameters (kind, range, default) and output series. No input. The server reads the installed indicators once, when it starts: one you install or remove in the app while it runs shows here after the agent restarts the server.

```json
{ "indicators": [
  { "id": "builtin.sma", "name": "SMA", "version": "0.2.0", "description": "Simple moving average",
    "builtin": true, "repaints": false,
    "params": [
      { "id": "period", "label": "Period", "kind": { "int": { "min": 1, "max": 1000 } }, "default": { "int": 20 } },
      { "id": "source", "label": "Source", "kind": { "choice": ["open", "high", "low", "close", "hl2", "hlc3", "ohlc4"] },
        "default": { "choice": "close" } }
    ],
    "series": [ { "id": "sma", "label": "SMA", "kind": "line", "pane": "price", "color": 0 } ] }
], "failed": [], "error": null }
```

### compute_indicator

Runs one indicator in the app's sandbox (the same runtime, limits and bars as the chart: every cached bar of the pair and timeframe, at most 100 000, after the same refresh as `get_candles`) and returns its last `lastN` values with the open times of their bars. A value is `null` where the indicator has none yet (before its first full window). Your chart's indicators are not changed.

| Input | |
| --- | --- |
| `id` | From `list_indicators`, e.g. `"builtin.rsi"`. |
| `params` | Values by parameter id, e.g. `{ "period": 50 }`; missing ones take their default. A parameter the indicator does not have, a value of the wrong type or outside the range is an error. |
| `source`, `symbol`, `timeframe` | The pair and timeframe. |
| `lastN` | 1 to 5000, default 200. |

```json
{ "id": "builtin.rsi", "symbol": "BTCUSDT", "timeframe": "1d", "lastN": 2 }
```

```json
{ "indicator": "builtin.rsi", "params": { "period": 14, "source": "close" },
  "source": "binance", "symbol": "BTCUSDT", "timeframe": "1d",
  "times": [1795737600000, 1795824000000],
  "series": [ { "id": "rsi", "values": [26.59, 26.87] } ],
  "log": null, "warning": null }
```

A marker series comes as `{ "id": "...", "markers": [ { "time": ..., "shape": "up", "text": null } ] }`. Indicator values are plain numbers: indicators compute in floating point (see [ADR 0002](adr/0002-indicator-runtime.md)).

### list_drawings

The drawings of a pair in paint order. Input: `source`, `symbol`. Every price in a `body` comes with its decimal string next to it: `pDecimal` beside each `p` (also inside the points `a`, `b`, `entry` and `points`), `stopDecimal` and `takeDecimal`. A drawing read here can be saved back as it is; the decimal fields are ignored on input.

```json
{ "instrument": { "symbol": "BTCUSDT", "priceScale": 2, "...": "..." },
  "drawings": [
    { "id": "mcp-1a2b-...", "source": "binance", "symbol": "BTCUSDT", "priceScale": 2,
      "body": { "kind": "hline", "p": 6000000, "pDecimal": "60000.00" }, "style": { "color": 0, "width": 1, "dash": false },
      "locked": false, "hidden": false, "z": 0, "updatedAt": 1795766400123 }
  ] }
```

### save_drawing

Saves a drawing with the same rules as the app ([Drawing tools](drawings.md)): a new one, or the one with the same `id` replaced. Returns the drawing as stored.

| Input | |
| --- | --- |
| `id` | Optional, 1 to 64 characters from `A-Z a-z 0-9 _ -`. Leave it out for a new drawing; the server makes one. |
| `source`, `symbol` | The pair. |
| `priceScale` | The scale of the prices in `body`: the pair's. |
| `body` | The shape, by `kind` (below). |
| `style` | Optional `{ "color": 0-7, "width": 1-4, "dash": false }`, default slot 0, width 1, solid. |
| `locked`, `hidden`, `z` | Optional, default `false`, `false` and `0`. On an update (an `id` that exists), a left-out `locked` or `hidden` keeps the stored value, so moving a drawing does not unlock or show it. A hidden drawing stays stored but is not shown on the chart until the user shows it again. |

| `kind` | Fields |
| --- | --- |
| `hline` | `p` |
| `trend` | `a`, `b` (points `{ "t": ms, "p": ticks }`), `extendLeft`, `extendRight` |
| `rect` | `a`, `b`, `extendRight` |
| `fib` | `a`, `b`, `levels` (1 to 16 numbers in −5..5, e.g. `[0, 0.382, 0.5, 0.618, 1]`) |
| `position` | `side` (`long` or `short`), `entry` (a point), `stop`, `take`, `endT` |
| `brush` | `points` (2 to 500 points) |
| `note` | `t`, `text` (1 to 2000 bytes) |

```json
{ "symbol": "BTCUSDT", "priceScale": 2,
  "body": { "kind": "trend", "a": { "t": 1795680000000, "p": 6050000 }, "b": { "t": 1795766400000, "p": 6185000 },
            "extendLeft": false, "extendRight": true } }
```

An open chart shows the new drawing the next time it loads that pair (switch pairs or timeframes, or restart). Replacing a drawing that alerts follow with one that is not an `hline` or a `trend`, or that is on another pair, deletes those alerts in the same write.

### delete_drawing

Deletes a drawing by `id`, and the alerts that follow it. An unknown id is not an error.

```json
{ "id": "mcp-1a2b-..." }
```

```json
{ "deleted": "mcp-1a2b-..." }
```

### position_outcome

How a long or short position played out over the cached candles of a timeframe, by the same rule as position drawings: the first bar after the entry bar that reaches the stop or the take decides, and a bar that reaches both counts as a stop and is marked `ambiguous`. The candles from `endT` back to the entry are fetched first, at most 5000 bars; an entry further back than that is refused with an error (`the entry is more than 5000 bars before endT`), so set `endT` closer or use a longer timeframe.

| Input | |
| --- | --- |
| `source`, `symbol`, `timeframe` | The pair and timeframe. |
| `priceScale` | The scale of the prices in `position`: the pair's. |
| `position` | `side`, `entry` `{ "t", "p" }`, `stop`, `take` (ticks), `endT` (ms, after the entry). |

```json
{ "symbol": "BTCUSDT", "timeframe": "1h", "priceScale": 2,
  "position": { "side": "long", "entry": { "t": 1795752000000, "p": 6177735 }, "stop": 6150000, "take": 6233205,
                "endT": 1795838400000 } }
```

```json
{ "status": "take", "exitTime": 1795773600000, "ambiguous": false, "r": 2.0, "warning": null }
```

`status` is `open`, `take` or `stop`; `r` is reward over risk on a take, −1 on a stop, 0 while open.

### run_replay

Reads a `.replay` file and returns its trades and statistics in R. The results are simulated again from the file's own candles and commands, exactly as the app does when you open it (see [Replay](replay.md)); nothing in the file is taken on trust.

Only an absolute path to a regular file ending in `.replay`, at most 32 MiB, is read. Give it the files you mean it to read.

```json
{ "path": "/Users/me/Desktop/BTCUSDT-1h.replay" }
```

```json
{ "instrument": { "symbol": "BTCUSDT", "priceScale": 2, "...": "..." }, "base": "1h",
  "candles": 620, "start": 1793970000000, "cut": 1794398400000, "caughtUpAt": null,
  "trades": [
    { "side": "long", "entryTime": 1793977200000, "entryFillTime": 1793980800000, "entryPrice": 6012000, "entryPriceDecimal": "60120.00",
      "initialStop": 5992000, "initialStopDecimal": "59920.00", "stop": 5992000, "stopDecimal": "59920.00",
      "take": 6052000, "takeDecimal": "60520.00", "exitTime": 1794006000000,
      "exitFillTime": 1794009600000, "exitPrice": 6052000, "exitPriceDecimal": "60520.00", "reason": "take", "ambiguous": false, "r": 2.0 }
  ],
  "stats": { "count": 1, "wins": 1, "losses": 0, "winRate": 1.0, "totalR": 2.0, "averageR": 2.0,
             "profitFactor": null, "maxDrawdownR": 0.0, "longestLosingStreak": 0 } }
```

`base` is the timeframe the replay stepped; `start` and `cut` are times (Unix ms), not bar numbers: the close time of the first replayed candle and of the last revealed one. `caughtUpAt` is the cut at which the replay caught up with real time and its backtest ended (a trade still open there has `reason: "unfinished"`), null for one that had not. A trade's `entryTime` and `exitTime` are the open times of the candles it filled on, `entryFillTime` and `exitFillTime` their close times (when the fill is known). Version 1 files are read too and come back the same way.

### list_alerts

Every alert, oldest first, active or fired. No input.

```json
{ "alerts": [
  { "id": "mcp-...", "source": "binance", "symbol": "BTCUSDT", "priceScale": 2,
    "kind": { "kind": "price", "price": 6000000, "priceDecimal": "60000.00" }, "direction": "below",
    "active": true, "createdAt": 1795766400123, "triggeredAt": null, "triggeredPrice": null }
], "note": "Alerts fire only while the Sandchart app is running." }
```

A fired alert has `active: false`, `triggeredAt` and `triggeredPrice` (with `triggeredPriceDecimal`).

### set_alert

Arms an alert ([Alerts](alerts.md)): a price alert, or an alert on an `hline` or `trend` drawing of the same pair. It fires once, when the price crosses the level in its direction (`above`, `below` or `cross`); wicks and gaps count. **Alerts fire only while the Sandchart app is running**: the app picks a new one up within a few seconds and shows an OS notification when it fires.

| Input | |
| --- | --- |
| `id` | Optional; an existing id replaces that alert. |
| `source`, `symbol` | The pair. |
| `priceScale` | The scale of `kind.price`: the pair's. Only a price alert needs it; a line alert takes its level from the drawing. |
| `kind` | `{ "kind": "price", "price": ticks }` or `{ "kind": "drawing", "drawingId": "..." }`. |
| `direction` | `above`, `below` or `cross`. |

```json
{ "symbol": "BTCUSDT", "priceScale": 2, "kind": { "kind": "price", "price": 6000000 }, "direction": "below" }
```

Returns the alert as stored, with the same `note`.

### delete_alert

Deletes an alert by `id`. An unknown id is not an error.

## Limits

| What | Limit |
| --- | --- |
| Search results | 50 |
| Candles per `get_candles` | 5000 |
| Values per `compute_indicator` | 5000 (computed over up to 100 000 bars) |
| Drawings per pair | 2000 |
| Active alerts | 100, on at most 30 pairs; 500 kept in all |
| Replay file | 32 MiB, 200 000 candles, 10 000 commands |
| Indicator run | The app's sandbox limits: memory, work and time (see [Writing indicators](indicators.md#limits-and-errors)) |

The instrument list is downloaded once per server start; after a failure, at most once a minute.

## Agent replay mode

`sandchart-mcp --replay-agent` lets an agent trade one [replay](replay.md) bar by bar, the way you do by hand: it sees the revealed bars, steps forward, opens and closes paper trades with a stop and a take, and gets the results in R. The desktop app can show the session live while it runs (see [Watching an agent](replay.md#watching-an-agent)). Nothing is traded for real, and the results come from the same simulation as a manual replay.

Start it with the same program, and `--data-dir` if the data folder is not the app's:

```sh
sandchart-mcp --replay-agent
sandchart-mcp --replay-agent --data-dir <folder>
```

**In this mode only the eight session tools exist.** The tools above (`get_candles`, `compute_indicator`, `run_replay` and the rest) are not registered, so there is no way to ask for a bar after the cut: a call to one of them is answered as not found. The server's instructions tell the agent the rules of the session (results in R, index prices, longs only). A refusal is an error result with a sentence that says what to change.

- [Anonymized sessions](#anonymized-sessions)
- [Tools of the mode](#tools-of-the-mode)
- [Candidate bars](#candidate-bars)
- [Limits of the mode](#limits-of-the-mode)
- [What the agent cannot see, and where that guarantee ends](#what-the-agent-cannot-see-and-where-that-guarantee-ends)
- [Running an agent](#running-an-agent)

### Anonymized sessions

`replay_begin` anonymizes by default (`anonymize` is `true`). Anonymization keeps the pair, the dates and the price level out of the answers, so that the agent cannot read the market off them. In a session where the agent names the pair and the start itself it still knows them; only a [preset session](#running-an-agent) keeps them from the model altogether. Even then the shape of a well-known move can be recognized (see [the guarantee](#what-the-agent-cannot-see-and-where-that-guarantee-ends)).

An anonymized answer has:

- **The pair is never named** in an answer, and **the session id is not shown** (it holds the clock at the start, which could date the session). A process runs one session, so the agent needs no id.
- **Prices are an index**: the close of the bar at the start is `100.0000`, every other price is scaled to it and written as a string with four decimals, such as `"98.5000"`. The agent sends stop and take as index strings too. One index step (`0.0001`) is one millionth of the first price.
- **Bars are labelled by number**, not by date: `"bar 9, Tue 08:00 UTC"` is the ninth bar after the start, which opened on a Tuesday at 08:00 UTC. Bar 0 is the bar at the start; earlier bars count down (`bar -1`). Times in trades and markers use the same labels.
- **Volume is relative**: a volume is a multiple of the mean volume of the bars revealed at the start, with two decimals (`"1.37"`).
- **Stop and take are rounded to the real tick grid.** A long's stop is rounded down, away from the entry; a take is rounded to the nearest tick. The answers of `replay_open_trade` and `replay_edit_trade` state the values as applied. A level must be between `0.0001` and `100000.0000`; any other is refused with `a level must be between 0.0001 and 100000.0000`, the same answer whatever the real price.
- **Indicators are computed on the index prices**, not on the real ones. A moving average or an RSI has the same shape, but its last digits can differ from the chart's. The markers that `until` stops on are computed the same way, so a step stops on a bar that `replay_status` marks.
- **Marker text with digits is withheld** (a text such as `"low 61443.01"` could carry a real price). The texts of `builtin.setups` (`PB`, `SW`, `PB+SW`) are kept.
- **Error messages are plain**: an engine message that could carry a time, a price or the pair is replaced by `the replay refused this request; the details are hidden in an anonymized session, and replay_status shows where the session is`.

With `"anonymize": false` prices are ticks at the pair's `priceScale` with a `<field>Decimal` next to each, times are Unix milliseconds, `replay_begin` also returns the `instrument` and the `sessionId`, and a trade's `side` reads `"buy"` or `"sell"`, as the agent sends it, in every session. The bars of `replay_status` are the exception: they always come as decimal strings, with an ISO time as the label (`2026-06-01T07:00Z`) and the volume as a decimal at the pair's `qtyScale`, not as ticks with a `<field>Decimal`. The answers below are anonymized.

### Tools of the mode

Inputs follow the rules above: camelCase, and an unknown field is an error.

#### replay_begin

Starts the replay of a pair, stepping the base timeframe from `start`. That bar and up to 500 bars before it are revealed. It first stores the pair's closed bars from the start up to now in the local cache (the same paging as `get_candles`), so that the app can rebuild the session from its own cache. One session at a time. On a server started with a [preset session](#running-an-agent) it takes no arguments at all: any of the six fields below is refused with `this server's session is preset by its owner; call replay_begin with no arguments`.

| Input | |
| --- | --- |
| `source` | Default `binance`. |
| `symbol` | The pair, e.g. `"BTCUSDT"`. Required. |
| `base` | The step timeframe: one of `1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1d 3d 1w 1M`. Required. |
| `start` | Open time (Unix ms) of the first bar of the replay. Required. |
| `anonymize` | Default `true`. |
| `allowShort` | Default `false`: sell trades are refused. |

```json
{ "symbol": "BTCUSDT", "base": "1h", "start": 1780297200000 }
```

```json
{ "base": "1h", "anonymized": true, "allowShort": false,
  "state": { "cut": "bar 0, Mon 07:00 UTC", "close": "100.0000", "openTrade": null, "closedTrades": 0,
             "stats": { "count": 0, "wins": 0, "losses": 0, "winRate": 0.0, "totalR": 0.0, "averageR": 0.0,
                        "profitFactor": null, "maxDrawdownR": 0.0, "longestLosingStreak": 0 },
             "caughtUp": false } }
```

Every answer that has a `state` shows the same fields: `cut` (the last revealed bar), `close` (its close), `openTrade`, `closedTrades`, `stats` in R and `caughtUp`. The next examples shorten it where it adds nothing.

#### replay_step

Reveals the next bars. Without `until` it reveals `bars` bars (default 1); with `until` it stops earlier, on the first [candidate bar](#candidate-bars).

| Input | |
| --- | --- |
| `bars` | 1 to 5000, default 1. The most bars this step reveals. |
| `until` | Optional: `{ "marker": { "module": id, "params": {...}, "shapes": ["up", "down", "dot"] } }` or `{ "touch": { "drawing": id } }`. `params` and `shapes` are optional. |

```json
{ "bars": 200, "until": { "marker": { "module": "builtin.setups", "shapes": ["up"] } } }
```

```json
{ "stopped": "candidate", "bars": 9, "newerError": null,
  "candidate": { "bar": "bar 9, Mon 16:00 UTC", "markers": [ { "shape": "up", "text": "SW" } ] },
  "state": { "cut": "bar 9, Mon 16:00 UTC", "close": "101.2400", "openTrade": null, "closedTrades": 0, "stats": { "...": "..." }, "caughtUp": false } }
```

A step that stopped at a candidate bar says what held there in `candidate`. For a marker it lists every marker of the module on that bar (also of shapes the step did not ask for; a text with a digit is withheld when anonymized). For a touch it names the drawing and its level at that bar: `{ "bar": "bar 12, Mon 19:00 UTC", "drawing": "hline-1", "level": "103.5000" }`, with ticks and `levelDecimal` without anonymization. It comes from the same check that stopped the step. Other steps have no `candidate`.

`stopped` says why the step ended: `candidate` (the condition held), `tradeClosed` (the open trade exited on the last bar), `maxBars` (all `bars` were revealed), `caughtUp` (the replay reached real time and its backtest ended) or `atEnd` (no bar is left to reveal; if newer bars could not be loaded, `newerError` says so and the next step tries again). `bars` is how many bars this step revealed.

#### replay_open_trade

Opens a trade at the last revealed close, with a stop and a take, both required. The fills are those of [Replay](replay.md#fills-and-r): the trade fills at the close of the last revealed bar; from the next bar on a stop or a take fills at its level, or at the bar's open when the bar opens beyond it; a bar that reaches both counts as the stop. The tool's description says the same.

| Input | |
| --- | --- |
| `side` | `buy`. (`sell` is refused unless the session allows shorts.) |
| `stop` | Below the entry: an index string like `"98.5000"` when anonymized, else integer ticks. |
| `take` | Above the entry, in the same terms. |
| `priceScale` | The pair's; required with ticks, not given in an anonymized session. |

```json
{ "side": "buy", "stop": "100.4000", "take": "102.8000" }
```

```json
{ "applied": { "stop": "100.4000", "take": "102.8000" },
  "state": { "cut": "bar 9, Mon 16:00 UTC", "close": "101.2400",
             "openTrade": { "side": "buy", "entry": "bar 9, Mon 16:00 UTC", "entryPrice": "101.2400",
                            "initialStop": "100.4000", "stop": "100.4000", "take": "102.8000",
                            "exit": null, "exitPrice": null, "reason": "open", "ambiguous": false, "r": 0.0 },
             "closedTrades": 0, "stats": { "...": "..." }, "caughtUp": false } }
```

A buy needs the stop below the entry and the take above it, or it is refused with the values as applied: `a buy needs its stop below the entry and its take above it: entry 101.2400 (the last close), stop 101.5000, take 102.8000 as applied`. Only one trade is open at a time: `a trade is already open; replay_close_trade closes it first`. If the trade opened but the session could not be written for the app (the database stayed locked), the error ends with `; the change stands, and replay_status shows where the session is`: the trade is open, so do not send it again. `replay_edit_trade` and `replay_close_trade` say the same.

#### replay_edit_trade

Moves the stop, the take or both of the open trade. They apply from the next bar. The new levels are checked against the last close like an opening.

| Input | |
| --- | --- |
| `stop`, `take` | At least one, in the same terms as in `replay_open_trade`. |
| `priceScale` | As in `replay_open_trade`. |

```json
{ "stop": "101.2400" }
```

```json
{ "applied": { "stop": "101.2400", "take": "102.8000" }, "state": { "...": "..." } }
```

With neither a stop nor a take it answers `replay_edit_trade needs a stop, a take or both`; with no trade open, `no trade is open; replay_open_trade opens one`.

#### replay_close_trade

Closes the open trade at the last revealed close. No input.

```json
{}
```

```json
{ "state": { "cut": "bar 14, Mon 21:00 UTC", "close": "102.1000", "openTrade": null, "closedTrades": 1, "stats": { "...": "..." }, "caughtUp": false } }
```

#### replay_status

The session's state, the last revealed bars, indicators computed over the revealed bars only, and the levels of the pair's lines at the cut.

| Input | |
| --- | --- |
| `lastBars` | 1 to 200, default 30. Newest last. |
| `indicators` | Up to 5 of `{ "module": id, "params": {...} }`, for example `{ "module": "builtin.ema", "params": { "period": 20 } }`. |
| `newOnly` | Default `false`. With `true`, only the bars revealed since this session's previous `replay_status`, still at most `lastBars`; the first call of a session shows the last `lastBars` as without it. |

```json
{ "lastBars": 2, "indicators": [ { "module": "builtin.ema", "params": { "period": 20 } }, { "module": "builtin.setups" } ] }
```

```json
{ "state": { "...": "..." },
  "bars": [
    { "label": "bar 13, Mon 20:00 UTC", "open": "101.9000", "high": "102.3000", "low": "101.7000", "close": "102.0000", "volume": "0.84",
      "ind": { "builtin.ema": { "ema": 101.31 } } },
    { "label": "bar 14, Mon 21:00 UTC", "open": "102.0000", "high": "102.2000", "low": "101.8000", "close": "102.1000", "volume": "1.12",
      "ind": { "builtin.ema": { "ema": 101.38 } } }
  ],
  "indicators": [
    { "module": "builtin.ema", "series": [] },
    { "module": "builtin.setups", "series": [ { "id": "setups", "markers": [ { "bar": "bar 14, Mon 21:00 UTC", "shape": "up", "text": "PB" } ] } ] }
  ],
  "levels": [ { "id": "hline-1", "kind": "hline", "level": "103.5000" } ],
  "trades": [
    { "side": "buy", "entry": "bar 4, Mon 11:00 UTC", "entryPrice": "100.2000", "initialStop": "99.6000", "stop": "99.6000",
      "take": "101.4000", "exit": "bar 8, Mon 15:00 UTC", "exitPrice": "101.4000", "reason": "take", "ambiguous": false, "r": 2.0 }
  ] }
```

- **`ind`** on each bar holds that bar's value of every line and histogram series (a band, such as Bollinger's `fill`, only shades between two of them and has no values of its own), by module id and then by series id (`null` where the indicator has no value yet), so a value never has to be matched to its bar by position. A module asked for more than once is keyed `builtin.ema`, `builtin.ema#2`, ... in the order asked. Indicator values are plain numbers.
- **`indicators`** lists every module asked for, with its marker series only: `{ "id": ..., "markers": [ { "bar": ..., "shape": "up", "text": "PB" } ] }`.
- **`levels`** lists the pair's horizontal lines and trend lines at the cut, with the ids that `until` takes in a `touch`.
- **`trades`** lists the closed trades, newest last, at most the last 20, shaped as in `replay_end` (the open one is `state.openTrade`; `state.closedTrades` counts them all). `reason` is `take`, `stop` or `manual`.
- **`omittedBars`**: with `newOnly`, when more new bars were revealed than `lastBars` shows, how many older new bars were left out. Absent otherwise.

#### replay_save

Saves the session as a new `.replay` file. The session goes on. The app opens the file with the same trades and numbers.

| Input | |
| --- | --- |
| `path` | The absolute path of a new file ending in `.replay`, in a folder that exists. An existing file is never overwritten. |

```json
{ "path": "/Users/me/Desktop/agent-run-1.replay" }
```

```json
{ "path": "/Users/me/Desktop/agent-run-1.replay" }
```

Without anonymization the answer also has `bytes`, the file's size; an anonymized one leaves it out, since the size hints at the price level.

A refusal says what is wrong: `"agent.replay" is not an absolute path`, `"/tmp/x.txt" is not a .replay file`, `the folder of "/nowhere/x.replay" does not exist` or `"/tmp/x.replay" already exists; name a new file`. The file holds the real candles and the real pair: anonymizing is only what the agent is shown.

#### replay_end

Ends the session and returns its trades and statistics in R. The process can then begin another session, unless the session was [preset](#running-an-agent): a preset session is played once per process. A session the agent does not end (its client closes the connection, a budget cap stops the run, it crashes) is ended when the connection closes, so the app shows it as finished.

```json
{}
```

```json
{ "trades": [
    { "side": "buy", "entry": "bar 9, Mon 16:00 UTC", "entryPrice": "101.2400", "initialStop": "100.4000", "stop": "101.2400",
      "take": "102.8000", "exit": "bar 14, Mon 21:00 UTC", "exitPrice": "102.1000", "reason": "manual", "ambiguous": false, "r": 1.02 }
  ],
  "stats": { "count": 1, "wins": 1, "losses": 0, "winRate": 1.0, "totalR": 1.02, "averageR": 1.02,
             "profitFactor": null, "maxDrawdownR": 0.0, "longestLosingStreak": 0 } }
```

`reason` is `take`, `stop`, `manual`, `open` or `unfinished`, as in [`run_replay`](#run_replay). Fills, R and statistics are those of [Replay](replay.md#fills-and-r).

### Candidate bars

An agent that steps one bar at a time spends most of its turns on bars with nothing to see. `replay_step` with `until` skips them: it reveals bars one by one and stops on the first newly revealed base bar where

- **an indicator marks the bar**: `{ "marker": { "module": "builtin.setups" } }` stops where the module puts a marker. With `shapes` only markers of those shapes count (`up`, `down`, `dot`); without it, any. Any indicator that draws markers works, your own included; `params` sets its parameters as in `replay_status`. **`builtin.setups`** marks two long setups:
  - `PB` (pullback): the close is above the EMA, the low touched it or went below it, and the previous `lookback` closes were all above it;
  - `SW` (sweep): the low is below the lowest low of the previous `lookback` bars and the close is back above that low.

  A bar with both gets one marker, `PB+SW`. Markers are long-side only and never repaint. Its parameters: `ema` (EMA period, 5 to 400, default 50), `lookback` (3 to 200, default 20), `pullback` and `sweep` (each on by default).
- **the price touches a drawing**: `{ "touch": { "drawing": "<id>" } }` stops where a bar reaches the level of that horizontal line or trend line, by the same rule as [alerts](alerts.md): the level at the bar's open lies within the bar's range, or the bar opened beyond it from a close on the other side (a gap). A bar after one that closed exactly on the level counts only when its own range reaches it. Take the id from `levels` in `replay_status`.

A step also stops when the open trade exits, and at the `bars` cap (default 1, at most 5000), so a trade is never skipped over and a step never runs on without end. A touch on a drawing that is not a horizontal or trend line is refused: `a step can stop at a touch of a horizontal or a trend line only`.

### Limits of the mode

| What | Limit |
| --- | --- |
| Sessions per server process | 1 at a time (`a replay session is already running; replay_end ends it first`); a preset session once (`this server's preset session has been played; start the server again for a new one`) |
| Bars per `replay_step` | 5000 (`bars must be 1 to 5000, not 6000`) |
| Bars per `replay_status` | 200 (`lastBars must be 1 to 200, not 201`) |
| Indicators per `replay_status` | 5 (`at most 5 indicators, not 6`) |
| Span stored by `replay_begin` | 60 pages of 1000 bars (60 000 bars) from the start to now. A longer one is refused with the earliest start that fits: `a replay stores at most 60000 1h bars from its start to now; the earliest start that fits is <Unix ms>` |
| Trades | Longs only, unless `replay_begin` was called with `allowShort`: `this session takes longs only; replay_begin with allowShort to allow shorts`. The flag cannot change during a session. In a preset session the text is `this session takes longs only; its owner did not allow shorts` |
| Replay file | The limits of [Replay](replay.md#limits) |

### What the agent cannot see, and where that guarantee ends

Every answer is built from the **revealed bars only**: the state, the bar summary, the indicator values (computed over the revealed bars, also after the replay catches up with real time) and the levels of the lines. The tools that read the whole cache do not exist in this mode. A test runs the same scripted session over two caches that are equal up to the cut and differ after it (no later bars, or a thousand random ones) and asserts that every answer is byte-for-byte the same.

That is a guarantee of this mode, not of the machine:

- **An agent that also has a shell or file access can read the SQLite file**, and the cache holds later bars (`replay_begin` stores the span up to now). Give a session agent no shell, no file tools and no other MCP servers; [Running an agent](#running-an-agent) shows how.
- **Horizontal lines you drew are shown** in `levels`, even if you drew them knowing later bars, since a line without a time cannot be placed on the timeline. **Trend lines with an anchor at or after the cut are left out**, and appear once the cut has passed their last anchor.
- **Index prices give away a coarse price.** One index step is a millionth of the first price, so for a pair whose price is fewer than about a million ticks (0.50 at two decimals, say) the index values sit on a coarser grid of whole ticks, and the step between them tells the first price.
- **Bar labels on a `1M` base count calendar months**, and the weekday of each month's first bar shows the month lengths, which can date the session.
- **A preset session is played once per server process**, so the agent cannot begin it again after seeing its bars. Restart the server for a new session.
- **Anonymization keeps the pair, the dates and the price level out of the answers, not the shape of a move.** Unless the session is preset, the agent passes `symbol` and `start` itself and so knows both. Only a preset session keeps them from the model altogether, and even then a well-known crash or rally can be recognized from its bars. For a session that is meant to measure skill, use a preset session on a span after the model's training cutoff.

### Running an agent

**Recommended: a preset session.** The owner fixes the pair, the timeframe and the start on the command line, so the model never learns the pair or the date, and cannot allow shorts or turn anonymizing off:

```sh
sandchart-mcp --replay-agent --pair <source>/<symbol> --base <timeframe> --start <unix ms> [--no-anonymize] [--allow-short]
```

| Flag | What it does |
| --- | --- |
| `--pair <source>/<symbol>` | The pair, e.g. `binance/BTCUSDT`. |
| `--base <timeframe>` | The step timeframe, one of `1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1d 3d 1w 1M`. |
| `--start <unix ms>` | The open time of a stored closed bar of that timeframe, as plain digits (no sign, no decimals). |
| `--no-anonymize` | Show the pair, dates and prices to the agent. Without it the session is anonymized. |
| `--allow-short` | Allow sell trades. Without it a sell is refused with `this session takes longs only; its owner did not allow shorts`. |

`--pair`, `--base` and `--start` go together, the other two need them, and all five need `--replay-agent`; a wrong combination or value stops the server at start with a message (`a preset session needs --pair, --base and --start together; missing: --start`), and so does a flag given twice (`--pair is given twice; give it once`). With a preset, `replay_begin` takes no arguments (any field is refused, see above), and the session is played once per process: after `replay_end`, or a begin that started the session and then failed, another `replay_begin` is refused with `this server's preset session has been played; start the server again for a new one`. A begin refused before the session started (an unknown pair, a start that is not a bar, too long a span, candles that could not be loaded) may be tried again. In an anonymized preset session, a `replay_begin` that cannot start says only `the preset session cannot start: its pair is unknown`, `... its start is not a stored bar of its timeframe`, `... its span is longer than this server loads` or `... its candles could not be loaded` (also when the failure comes after the session started); the detail goes to the server's stderr.

**Simple mode:** `sandchart-mcp --replay-agent` without a preset. The agent chooses the pair, the timeframe and the start in `replay_begin` itself, so it knows them, and anonymizing only hides them from the answers.

Claude Code can run a session headless, with its tools limited to this server. Write the server's settings to `agent.json`:

```json
{ "mcpServers": { "sandchart": { "command": "sandchart-mcp",
  "args": ["--replay-agent", "--pair", "binance/BTCUSDT", "--base", "1h", "--start", "1780297200000"] } } }
```

Write what the agent should do to `prompt.md` (an example is below), then run:

```sh
claude -p "$(cat prompt.md)" --mcp-config agent.json --strict-mcp-config \
  --tools "" --allowedTools "mcp__sandchart__replay_*" --max-budget-usd 5
```

| Flag | What it does |
| --- | --- |
| `--mcp-config agent.json` | Loads the server defined above. |
| `--strict-mcp-config` | Uses only that file: the agent gets none of your other MCP servers, including the full `sandchart` server with `get_candles`. |
| `--tools ""` | Turns off Claude Code's built-in tools (shell, files, web), so there is no way to read the SQLite file. |
| `--allowedTools "mcp__sandchart__replay_*"` | Lets the agent call the session tools without asking each time. |
| `--max-budget-usd 5` | The most the run may spend on API calls (it works with `-p` only). It ends a stuck run. |

A starting prompt. It names no pair and no date:

```text
You are a discretionary trader replaying past market data. Trade longs only.
Call replay_begin with no arguments. Use replay_step with until on the module
builtin.setups to skip to candidate bars, then look at the situation with
replay_status (the last 60 bars, an EMA and the levels) before you decide.
Open a trade only when you would take it, and always set a stop and a take. Manage the
trade with replay_edit_trade or replay_close_trade. When the data ends or you have made
about twenty decisions, call replay_save with the path /Users/me/Desktop/agent-run-1.replay
and then replay_end, and report the result in R.
```

In simple mode, start the prompt with the pair instead: `Start with replay_begin (symbol ETHUSDT, base 1h, start 1780297200000).` Open the app, start a replay and press **Watch agent** to follow the session while it runs. Other MCP clients work too if they can be restricted to this server's tools, with no shell, no file tools and no other servers; the flags above are Claude Code's way to do that.

## Working next to the app

The server and the app may run at the same time. Both use the same SQLite file in WAL mode: reads never wait, and a write waits up to 5 seconds for the other program's write instead of failing. The server never deletes indicator files or compiled modules; that is the app's job.

- Drawings the agent saves appear on your chart the next time the app loads that pair.
- Indicators you install or remove in the app reach the server when it starts again (most agents restart it with a new session).
- Alerts the agent sets or deletes are armed or disarmed by a running app within a few seconds, and show in its alerts panel. While the app is closed they are stored and start when the app starts.
- The server works while the app is closed too: candles, indicators, drawings and replays need only the database (and the exchange for candles that are not cached yet).

## Privacy

The server adds no host. It talks only to the market-data hosts in [Privacy and network](../README.md#privacy-and-network) (`data-api.binance.vision` for the instrument list and candles), through the same client as the app: the instrument list once per process, the newest candles on each candle call, older ones only when they are not cached. It opens no port and listens on no network; it only reads stdin and writes stdout. In [agent replay mode](#agent-replay-mode) the server adds no outgoing host either; the model is called by your own agent program, not by Sandchart. Outside Sandchart's own folders (its database, installed indicators and compiled-module cache) it reads only the `.replay` file you name through `run_replay`. In agent replay mode `replay_save` also writes: it creates a new `.replay` file at the absolute path the agent names, in a folder that exists, and never overwrites a file. Your agent sees what the tools return; what the agent does with it is up to the agent and its provider.

## Troubleshooting

- **"database schema version 7 is newer than supported version 6"**: the app is newer than the server. Install the server of the same version.
- **"database schema version 5 is older than this program's version 6; update the Sandchart app first"**: the server is newer than the app. Update the app and start it once; it upgrades its database, and the server then opens it.
- **"database is locked"**: the other program held a write for more than 5 seconds. Try again.
- **The first indicator call is slow**: the server compiles the built-in indicators once, unless the app has already done it on this machine.
- The server writes its own messages to stderr; MCP clients usually show them in their log of the server.
