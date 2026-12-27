# Sandchart

**An open-source desktop chart terminal written in Rust.** Fast charts for Binance spot, Lighter spot and Lighter perpetuals, with a local candle cache. Sandchart uses public data and needs no exchange credentials.

[![CI](https://github.com/kennnyz/sandchart/actions/workflows/ci.yml/badge.svg)](https://github.com/kennnyz/sandchart/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/kennnyz/sandchart)](https://github.com/kennnyz/sandchart/releases/latest)
![Licence: MIT OR Apache-2.0](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)
![Platforms: macOS, Windows, Linux](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-lightgrey)
[![sandchart MCP server on Glama](https://glama.ai/mcp/servers/kennnyz/sandchart/badges/score.svg)](https://glama.ai/mcp/servers/kennnyz/sandchart)

**[Download the latest release](https://github.com/kennnyz/sandchart/releases/latest)** · [Install notes](#install) · [Website](https://pump-journal.com/sandchart)

![Sandchart replaying BTCUSDT 1h: a closed paper trade with its result, an EMA, the watchlist and price alerts](docs/screenshot-replay.jpg)

<sub>A replay on Binance data in version 0.7: one closed paper trade with its result in R and in money, an EMA, the watchlist and price alerts.</sub>

## Why Sandchart

- **Your machine, your data.** Candles are cached in a local SQLite file. Charts open from cache instantly and keep working offline. There is nothing to sign in to and no telemetry.
- **Nothing to steal.** The app never asks for exchange keys and only talks to the public market-data hosts of enabled exchanges and, for updates, to GitHub (see [Privacy and network](#privacy-and-network)).
- **Exact numbers.** Prices and volumes are integers counted in the pair's tick and lot size, from the exchange to the screen. No floating-point money anywhere in the core.
- **Our own renderer.** The chart is a small Canvas 2D engine written for this project, not a wrapped charting library. A frame takes well under a millisecond to draw.
- **Built to be extended.** Indicators are WebAssembly modules that run in a sandbox: they cannot read your files or reach the network. Drawing tools, a replay anyone can reproduce from a shared file, alerts and a local MCP server for AI agents build on the same core.

## Features

- **Chart.** Candles with volume over the price, in a pane of its own or hidden, pan and zoom with mouse or trackpad (pinch included), a crosshair with an OHLC legend (its prices and the indicator values can be hidden from the chart menu or Settings), auto and logarithmic scale, a countdown to the candle close. Dragging the chart up or down turns auto scale off; a double-click on the price axis turns it back on. Timeframes from 1 minute to 1 month. Binance serves each natively. Lighter intervals that the exchange does not serve are built from its smaller candles. Candles are cached locally. A right click opens the chart menu; the app opens the last pair and timeframe again on start.
- **Images of the chart.** Copy the chart (Alt+C or the camera button) or save it as a PNG, with its legend and a name strip; alert levels stay off the image unless you turn them on.
- **Live data without gaps.** The forming candle updates over WebSocket. After a dropped connection or a sleeping laptop the missed candles are fetched again. A Binance connection that goes silent is pinged after 5 s and dropped when nothing answers, and while the exchange cannot be reached it is tried again every 5 s at most, so the chart is live again a few seconds after the network is. Binance streams together make at most 200 connection attempts in 5 minutes, under Binance's limit of 300. Other retries back off (1, 2, 4… up to 30 s) and honour Binance's `Retry-After`.
- **Search and watchlist.** Search over instruments from enabled exchanges (Cmd/Ctrl+K, or just type a letter at the chart; a digit changes the timeframe, in any keyboard layout) and a watchlist with last price and 24 h change: add with the `+` button, drag to reorder, hide the panel to give the chart more room.
- **Indicators.** SMA, EMA, Bollinger bands, VWAP with deviation bands, RSI, MACD, ATR, Stochastic, a moving average of volume and a long-setups marker are built in. Your own run as sandboxed WebAssembly modules, over the candles or in panes of their own, and a repaint check warns about indicators that change their past. See [Writing indicators](docs/indicators.md).
- **Drawing tools.** Trend lines, horizontal levels, rectangles, Fibonacci retracements, long and short positions with their outcome, a brush, notes on bars and a ruler. Drawings are stored per pair, show on every timeframe, snap to bar prices with the magnet and undo with Cmd/Ctrl+Z. See [Drawing tools](docs/drawings.md).
- **Replay.** Step or play through history bar by bar with no future bar on screen. Place market and limit orders into one position with one stop and a draggable take, and see the results in R and in money with a fee. A saved `.replay` file carries its own candles, so anyone opens it offline and gets the same trades and numbers. See [Replay](docs/replay.md).
- **Alerts.** A price alert at the crosshair price (Alt+A) or an alert on a horizontal or trend line, crossing above, below or either way. Each fires once with an OS notification. They run while the app is open, on your machine only. See [Alerts](docs/alerts.md).
- **An MCP server for AI agents.** `sandchart-mcp` gives Claude Code, Claude Desktop, Cursor and other MCP clients your candles, indicators, drawings, position outcomes, replay results and alerts, from the same local database as the app. No tool can trade. See [MCP server](docs/mcp.md). The server is also listed on [Glama](https://glama.ai/mcp/servers/kennnyz/sandchart), where you can browse its tools and quality score.
- **Look.** Candles, bars, line, area and Heikin Ashi; monochrome by default, with green and red or blue and orange presets (color otherwise only in numbers and indicator series), dark and light themes, English and Russian interface.
- **Platforms.** macOS (Apple silicon and Intel), Windows and Linux.

### An agent can trade a replay

With `sandchart-mcp --replay-agent` an AI agent paper-trades a replay bar by bar, with no way to see a bar after the cut. It draws levels, trend lines and zones, leaves notes and switches indicators on, and the app shows its session live, read-only. A finished session can be reviewed from the start. See [Agent replay mode](docs/mcp.md#agent-replay-mode) and [Watching an agent](docs/replay.md#watching-an-agent).

![Sandchart reviewing a saved agent session with the agent's levels, a note and indicators](docs/screenshot-agent.jpg)

<sub>Reviewing a saved agent session: the agent's levels, its note for the bar and the indicators it switched on.</sub>

## Install

Download the file for your system from the [Releases](../../releases) page:

| System | File |
| --- | --- |
| macOS, Apple silicon | `Sandchart_<version>_aarch64.dmg` |
| macOS, Intel | `Sandchart_<version>_x64.dmg` |
| Windows | `Sandchart_<version>_x64-setup.exe` |
| Linux | `.AppImage` or `.deb` |

The builds are not signed with an OS code-signing certificate yet, so the operating system will warn you the first time. Updates are signed with the project's own key (see [Updates](#updates)).

Each version may migrate the local database (watchlist, cache, indicator settings, drawings, alerts). The data is kept, but an older version refuses to open a migrated database: 0.6 moved it to schema 7, which 0.5 cannot read; 0.7 keeps schema 7; 0.8 moves it to schema 8 (settings and modules), which 0.7 and its `sandchart-mcp` cannot read. Back up the file first if you may want to go back. `sandchart-mcp` never migrates a database an older app still uses; update the app first.

### macOS

The quickest way is one command in Terminal. It downloads the latest build for your Mac from the Releases page, checks it against `SHA256SUMS` and puts Sandchart in Applications:

```sh
curl -fsSL https://raw.githubusercontent.com/kennnyz/sandchart/main/install.sh | sh
```

macOS checks an app with Gatekeeper only when a browser marked the download as coming from the internet. Files fetched with `curl` carry no such mark, so Sandchart installed this way opens without the warning below. Run the same command again to reinstall. The script is short: [read it](install.sh) before you run it.

If you download the `.dmg` in a browser instead:

1. Open the `.dmg` and drag Sandchart to Applications. Run it from there, not from the disk image or Downloads (see [Updates](#updates)).
2. Try to open it once. macOS says it cannot verify the app.
3. Open System Settings, Privacy & Security, scroll to the message about Sandchart and click Open Anyway.

If you prefer a terminal, `xattr -dr com.apple.quarantine /Applications/Sandchart.app` removes the quarantine flag.

### Windows

Run `Sandchart_<version>_x64-setup.exe`. It installs for your user only and does not ask for administrator rights. If SmartScreen shows "Windows protected your PC", click More info, then Run anyway.

### Linux

For the AppImage: `chmod +x Sandchart_*.AppImage`, then run it. For the `.deb`: `sudo apt install ./Sandchart_*.deb`.

<details>
<summary>Coming from version 0.1</summary>

Version 0.1 cannot update itself. Install the newest version by hand once; later versions update from inside the app. On Windows, uninstall 0.1 first (Settings → Apps → Sandchart), then run the setup. Your data is kept.

</details>

## Updates

Sandchart can update itself. Ten seconds after it starts, and then once a day by the wall clock while it stays open, it asks GitHub for a small file (`latest.json`) that names the newest release. If there is a newer version, a banner appears in the status bar. Press **Update and restart**: the app downloads the update, checks its signature against the project's public key built into the app, installs it and restarts. An update with a bad signature is refused. **Later** hides the banner until the next start.

To check by hand, or to turn the automatic check off, click the version in the status bar: **Check for updates** and **Check automatically**. With the automatic check off, Sandchart makes no update request until you press **Check for updates**.

- **macOS:** run Sandchart from `/Applications`. A copy started from the disk image or straight from Downloads is run by macOS from a read-only path (App Translocation) and cannot replace itself. The banner then asks you to move the app to Applications first.
- **Windows:** the installer runs in passive mode (a progress window, no questions) and needs no administrator rights.
- **Linux:** the AppImage updates in the app. A `.deb` install does not: the banner shows the release page address, so install the new `.deb` yourself.
- A failed check at start is silent and tried again later. A failed manual check or download shows the error and a Retry button.

## Verify your download

Every release has a `SHA256SUMS` file and a build provenance attestation made by GitHub Actions.

Check the checksum (run in the folder with the downloads):

```sh
sha256sum --check --ignore-missing SHA256SUMS      # Linux
shasum -a 256 --check --ignore-missing SHA256SUMS  # macOS
```

On Windows, compare `Get-FileHash .\Sandchart_<version>_x64-setup.exe` with the matching line in `SHA256SUMS`.

Check that the file was built by this repository's workflow, with the [GitHub CLI](https://cli.github.com/):

```sh
gh attestation verify Sandchart_<version>_aarch64.dmg --repo kennnyz/sandchart
```

## Write your own indicators

Indicators are WebAssembly modules. The [guide](docs/indicators.md) shows how to write one in Rust, or how to hand the job to your coding agent. You need the `sandchart-indicator` command: download the archive for your system (`sandchart-indicator-<target>.tar.gz`, or `.zip` on Windows) from the [Releases](../../releases) page and put the binary on your `PATH`, or build it from a clone:

```sh
rustup target add wasm32-wasip2
git clone https://github.com/kennnyz/sandchart && cd sandchart
cargo build --manifest-path indicators/Cargo.toml --target wasm32-wasip2 --release
cargo install --path crates/indicator-cli
```

## Architecture

Sandchart is one desktop binary. A Rust core owns the data; a thin TypeScript UI draws it.

```mermaid
flowchart LR
    subgraph app["Sandchart app"]
        direction TB
        ui["UI in a WebView<br/>React + TypeScript<br/>own Canvas chart renderer"]
        subgraph core["Rust core"]
            direction LR
            engine["engine<br/>cache-then-fetch, live updates,<br/>gap backfill, connection state"]
            data["data<br/>Public REST + WebSocket providers"]
            store[("store<br/>SQLite cache")]
            corecrate["core<br/>exact decimal ticks,<br/>timeframes, candles"]
            host["indicators<br/>wasmtime sandbox: no files,<br/>network or clock"]
        end
        ui -- "commands" --> engine
        engine -- "events + live channel" --> ui
        engine --> data
        engine --> store
        engine -- "all cached candles" --> host
        data --> corecrate
        store --> corecrate
    end
    binance["Binance public market data<br/>data-api.binance.vision (REST)<br/>data-stream.binance.vision (WebSocket)"]
    data <--> binance
    lighter["Lighter public market data<br/>mainnet.zklighter.elliot.ai (REST and WebSocket)"]
    data <--> lighter

    mcp["sandchart-mcp<br/>stdio MCP server for AI agents"]
    mcp -- "same engine, same SQLite file" --> store
```

| Crate or folder | What it does |
| --- | --- |
| [`crates/core`](crates/core) | Shared types: instruments, candles, timeframes, and decimal strings parsed into integer ticks without floats. |
| [`crates/store`](crates/store) | The SQLite cache: instruments, candles per pair and timeframe, the start of each pair's history, and the watchlist. Migrations go up and down. |
| [`crates/data`](crates/data) | Data providers behind one `Provider` trait. Binance and Lighter: pair list, history pages, 24 h changes, and a live WebSocket stream that reconnects with backoff and an idle timeout. |
| [`crates/engine`](crates/engine) | The brain: serves charts from cache first, fetches only what is missing, keeps live subscriptions, backfills gaps after reconnects, and tracks the connection state. |
| [`crates/indicators`](crates/indicators) | The indicator host: runs WebAssembly indicators in a sandbox (no files, network, env or real clock) under memory and work limits, and checks what they declare and return. The built-in indicators are compiled in. |
| [`crates/indicator-cli`](crates/indicator-cli) | The `sandchart-indicator` command for authors: `new`, `build` and `test`, using the same host as the app. |
| [`crates/mcp`](crates/mcp) | The `sandchart-mcp` server for AI agents: stdio only, on the same engine and SQLite file as the app, with the agent replay mode. A ready Claude Code subagent is in [`examples/claude-code`](examples/claude-code). |
| [`indicators`](indicators) | The indicator SDK (`sandchart-indicator`, with the contract `sdk/wit/indicator.wit`), the built-in indicators, and test modules for the host. A separate Cargo workspace that builds for WebAssembly. |
| [`app/src-tauri`](app/src-tauri) | The desktop shell: exposes the engine to the UI as typed commands and a live-event channel, with a strict content security policy and no file-system or shell access. |
| [`app/ui`](app/ui) | The interface: Canvas chart, search, watchlist, status bar and states. It runs in a normal browser against a built-in mock too, which is how the end-to-end tests work. |

### How candles get to the screen

```mermaid
sequenceDiagram
    participant UI
    participant Engine
    participant Cache as SQLite cache
    participant Binance

    UI->>Engine: open BTCUSDT, 1h
    Engine->>Cache: cached candles?
    Cache-->>Engine: what is stored
    alt cache is stale or empty
        Engine->>Binance: newest page (up to 1000 candles)
        Binance-->>Engine: candles
        Engine->>Cache: save
    end
    Engine-->>UI: page of candles
    UI->>Engine: subscribe to live updates
    loop every 1-2 s
        Binance-->>Engine: forming candle (WebSocket)
        Engine-->>UI: update the last candle
    end
    Note over Engine,Binance: closed candles are saved.<br/>After a dropped connection only the missed candles are fetched.
    UI->>Engine: scrolled to the left edge
    Engine->>Binance: one older page
    Engine->>Cache: save
    Engine-->>UI: older candles
```

Nothing is reloaded wholesale: a chart you have opened before comes straight from the cache, and the exchange only sees requests for candles the cache does not have.

## Build from source

You need Rust (stable, installed with [rustup](https://rustup.rs/)) with the `wasm32-wasip2` target (`rustup target add wasm32-wasip2`), Node.js 22 and pnpm 10. On Linux also install the Tauri system packages:

```sh
sudo apt-get install -y build-essential libwebkit2gtk-4.1-dev libxdo-dev libssl-dev \
  libayatana-appindicator3-dev librsvg2-dev
```

Then:

```sh
cargo build --manifest-path indicators/Cargo.toml --target wasm32-wasip2 --release   # the built-in indicators, embedded in the app
pnpm --dir app/ui install --frozen-lockfile
pnpm --dir app/ui tauri build    # macOS and Linux shell; bundles land in target/release/bundle/
```

On Windows the `tauri` script in `app/ui/package.json` does not work in `cmd`; run the CLI from the `app` folder instead: `cd app` and `node ui/node_modules/@tauri-apps/cli/tauri.js build`.

The UI also runs in a normal browser against a built-in mock, without Rust: `pnpm --dir app/ui dev`.

Tests:

```sh
cargo test --workspace
pnpm --dir app/ui test
pnpm --dir app/ui exec playwright install chromium && pnpm --dir app/ui exec playwright test
```

Contributors and coding agents: see [AGENTS.md](AGENTS.md).

## Privacy and network

Sandchart holds no exchange API keys, has no accounts and sends no telemetry. The only outgoing connections are to the hosts of its modules. **Settings → Modules** (Cmd/Ctrl+comma) lists every module with its hosts and its switch. A module that is off makes no requests: the app refuses a connection to a host that no module that is on declares, before anything is sent. Its cached candles stay and its charts open from the cache; its alerts wait until it is on again. **Clear data** on a module that is off deletes its cached candles and nothing you made.

The list is what Sandchart's own code contacts. A system proxy, the system's DNS resolver and certificate checks of the operating system work as for any program.

The modules:

**Binance spot** (on until you turn it off):

- `data-api.binance.vision` (REST: instruments, candles, 24 h change)
- `data-stream.binance.vision` (WebSocket: live candles)
- only when those do not work from your network: Binance's other public hosts for the same data, `api.binance.com`, `api-gcp.binance.com`, `api1.binance.com`, `api2.binance.com`, `api3.binance.com` and `api4.binance.com` (REST) and `stream.binance.com` on port 9443 or 443 (WebSocket). A host that cannot connect, sends nothing for 10 seconds, or answers with something other than the data is left for the next one, and the one that works is used from then on until the app closes. Some networks freeze connections to the first two hosts after the first few kilobytes; this is what keeps charts loading there.

**Lighter** (off by default): enable it under **Settings → Modules → Lighter** and confirm the network hosts. Find spot pairs such as `UNI-USDC` and perpetuals such as `BTC-PERP` in the symbol search.

- `mainnet.zklighter.elliot.ai` (HTTPS REST: instruments, candles and 24 h quotes; WSS: live candles)

**Updates** (always on):

- `github.com` (the static update file `latest.json`, and the download link for an update, which redirects to the next host)
- `*.githubusercontent.com` (the update file itself; today GitHub serves it from `release-assets.githubusercontent.com`, and it has moved it between hosts under this name before)

The update requests are plain downloads of public files. Nothing about you or your charts is sent. To stop the automatic check, turn off **Check automatically** in **Settings → About** or in the menu of the version in the status bar.

Alerts add no host: their live prices come from the same WebSocket hosts as the chart's, and their notifications are shown by your operating system, with no push service in between.

The MCP server (`sandchart-mcp`) adds no host either: it fetches candles from the same REST hosts as the app (the newest page on each call, older ones only when they are not cached) and refreshes the instrument list from there once per process. It opens no port and reads no file outside Sandchart's own folders except a `.replay` file you name. In agent replay mode `replay_save` also writes a new `.replay` file at a path the agent names; it never overwrites an existing file. What your agent does with the answers is between you and the agent.

The agent replay mode (`sandchart-mcp --replay-agent`) adds no outgoing host and no port either. The model is called by your own agent program, not by Sandchart; the app only reads the session from the local database.

Your watchlist, drawings, alerts and cached candles stay in a local SQLite file in your user data folder.

## Releases

Sandchart is early and moves fast. The newest version is always on the [Releases](../../releases) page.

| Version | What it added |
| --- | --- |
| 0.1 | Live Binance charts, local cache, own renderer, search, watchlist, themes |
| 0.2 | Indicators as sandboxed WebAssembly modules, with an SDK and a command to build and test them; one-button self-update |
| 0.5 | Drawing tools, replay across timeframes with paper trades and a shareable `.replay` file, price and line alerts, the MCP server for AI agents |
| 0.6 | Agent replay mode: an AI agent trades a replay with anonymized prices and dates and no view of later bars, and the app follows the session live |
| 0.7 | Replay orders: market and limit orders, adding to one position, partial closes, results in R and in money with a fee. Files with orders are `.replay` version 4, which 0.6 cannot open |

Planned for 1.0: builds signed with OS code-signing certificates. The design decisions are recorded in [`docs/adr`](docs/adr).

## Third-party notices

Bundled fonts, under the SIL Open Font License 1.1 (licence texts in `app/ui/src/assets/fonts`):

- IBM Plex Sans
- IBM Plex Mono
- Space Grotesk

Rust dependencies under the MPL-2.0 (file-level copyleft, used unmodified, allowed as exceptions in `deny.toml`): `cssparser`, `cssparser-macros`, `selectors`, `dtoa-short`, `option-ext`. All of them come in through Tauri.

The WebAssembly runtime (wasmtime, cranelift and the WASI crates) is Apache-2.0 WITH LLVM-exception, which `deny.toml` allows for every crate.

Every other dependency must be MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib or Unicode-3.0; `cargo deny check` enforces this in CI. Interface icons are from [Lucide](https://lucide.dev) (ISC); the chart-tool icons in `app/ui/src/icons.tsx` are the project's own.

## Licence

Dual-licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT licence](LICENSE-MIT), at your option.
