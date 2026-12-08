# AGENTS.md

Guide for coding agents and contributors. Read it before changing anything.

## What this is

Sandchart is a desktop chart app: a Rust core (candles, providers, SQLite cache) behind a Tauri 2 shell, with a React + TypeScript UI that draws the chart on its own Canvas. All data and logic live in Rust; the UI only draws. Outside Tauri the UI talks to a browser mock (`app/ui/src/backend/mock.ts`), which the Playwright tests use.

## Repo map

| Path | What |
| --- | --- |
| `crates/core` | Types shared by everything: `Candle`, `Instrument`, `Timeframe` (with Binance bucket boundaries: `bucket_start`, `close_time`, `builds_from`), tick/price scaling. No I/O. `drawing.rs` holds the `Drawing` model and its validation, `position.rs` the outcome of a position (`resolve`), used by the engine and by replay. `aggregate.rs` builds higher-timeframe candles from base candles (`aggregate`). `orders.rs` holds the order book model (orders, fills, the position, money). `replay.rs` simulates a replay session over base candles up to a cut time (`simulate`, `revealed`, `stats`) and reads and writes the `.replay` file (`ReplayFile`, version 4 is the newest (an account and order commands), version 3 (version 2 plus `marks`, written only when there are marks), version 1 converted on read; `candle_hash`, limits). See ADR 0008. |
| `crates/store` | SQLite storage (rusqlite), versioned migrations in `crates/store/migrations`. |
| `crates/data` | The `Provider` trait and its implementations (`binance/`). Fixtures and wiremock tests in `crates/data/tests`. |
| `crates/engine` | `Engine`: caching, paging, live updates, connection state. Holds providers as `Arc<dyn Provider>`. `replay.rs` holds the one replay session over closed base candles and a cut time (`replay_start`, `replay_step`, `replay_set_base`, `replay_command`, `replay_set_account`, `replay_state(tf, …)`, `replay_export`, `replay_file_name`, `replay_open`, `replay_exit`); steps past the loaded candles load newer ones, and with none left it has caught up with real time: the backtest ends at that cut (`caught_up_at`; the open trade is `unfinished`) and the pair's live data flows again for display only. Until then live events of its instrument are held back and indicators and position outcomes of its instrument compute over its revealed bars, aggregated to the chart's timeframe (`replay_bars`, a snapshot taken out of the lock). See ADR 0008. |
| `crates/indicators` | The indicator host: loads indicator WebAssembly modules (wasmtime), runs them in a sandbox under memory and fuel limits, checks `meta` and output, runs the repaint check. Embeds the built-in modules with `include_bytes!`. |
| `crates/indicator-cli` | The `sandchart-indicator` author tool (`new`, `build`, `test`) and its project template in `template/`. |
| `indicators/` | A separate Cargo workspace (own `Cargo.lock`) built for `wasm32-wasip2`: `sdk` (the published `sandchart-indicator` crate and the contract `sdk/wit/indicator.wit`), `builtin/*` (SMA, EMA, Bollinger, VWAP, RSI, MACD, ATR, Stochastic, volume MA, setups; the UI draws `builtin.volume_ma` over the volume bars, see `drawsOnVolume` in `app/ui/src/chart/indicators.ts`), `testguests/*` (modules that misbehave on purpose, for host tests). |
| `app/src-tauri` | Tauri shell: commands and events over the engine. `tauri.conf.json` is here. |
| `app/ui` | React UI, own Canvas chart (`src/chart`), i18n (`src/i18n`), unit tests (vitest) and e2e (`e2e/`, Playwright). |
| `app/ui/src/chart/drawings` | Drawings on the chart: `registry.ts` (the `ToolDef` contract and `TOOLS`), one module per tool in `tools/`, `state.ts` (selection, placement, undo), `layer.ts` (painting on the base and overlay canvases, pointer input), `geometry.ts`, `magnet.ts`, `ruler.ts`, `keys.ts`. `src/state/drawings.ts` stores changes through the backend. User guide: `docs/drawings.md`. See ADR 0004. |
| `app/ui/src/state/replay.ts`, `app/ui/src/chart/replay.ts` | Replay in the UI: the controller (start, step, play timer, trade commands, save, open, keys) and the chart layer (closed trades from entry to exit, fill markers, the position and pending orders as lines whose × and drags send close, cancel, modify and protect, the cut, the start picker). `ReplayBar.tsx` (the bar centred under the chart) and `ReplayStats.tsx` (the results panel under it) in `src/components`; `src/timeframes.ts` holds the bucket rules (`buildsFrom`, `bucketStart`, `closeTime`) the update-interval choices and the mock share; `backend/mockReplay.ts` is the TEST-ONLY copy of the simulation for the browser mock. User guide: `docs/replay.md`. See ADR 0005. |
| `crates/core/src/alert.rs`, `crates/engine/src/alerts.rs` | Alerts (ADR 0007, 0015): the model, trend line levels (`Level::at`: linear in ticks, or for a log line a power computed with `libm`; `channel_parallel` for a channel's other edge), what a drawing alert watches (`Watch::of_drawing`: one level or a channel's two edges; the only list of kinds an alert can follow), the firing rule (`fires`) and the replay touch rule (`touches`) in core; in the engine the armed set, one live stream per pair with an active alert (the chart's when it shows the pair, else the engine's own 1-minute one, started by `run_alerts`), the stream cap `MAX_LIVE_STREAMS` over both, and `AlertEvent`. Tauri shows fired ones as OS notifications from Rust (`app/src-tauri/src/alerts.rs`). In the UI `src/state/alerts.ts`, `components/AlertsPanel.tsx`, `src/chart/alerts.ts` (active price alerts as levels on the base layer, removed from their right-click menu), and `src/chart/plus.ts` (the + at the crosshair price label, painted on the overlay, and the items of its menu); `backend/mockAlerts.ts` is the TEST-ONLY copy of the firing rule; the level rule and `watchOf` (`src/alertLevel.ts`) are shared by the mock and the UI, which asks `watchOf` which drawings carry an alert and shows a line alert's level now (a log level there uses `Math.log`/`Math.exp` and may be a tick off the engine; the tests allow that); `tickLine` in `src/chart/drawings/geometry.ts` draws a sloped line along that level. `src/sound.ts` plays `src/assets/alert.wav` (written by `scripts/make_alert_sound.py`) when an alert fires. User guide: `docs/alerts.md`. |
| `crates/core/tests/fixtures/alerts.json` | Hand-written alert cases (levels, firing, validation) read by `crates/core/tests/alert.rs` and `app/ui/src/backend/mockAlerts.test.ts`, and the replay touch rule (`touches`), read by the Rust test only. Add a case for every rule change, computed by hand. |
| `crates/core/tests/fixtures/replay.json` | Hand-written replay cases (simulate, stats, files with their sha256, aggregation, views of a higher timeframe, re-base candles) read by `crates/core/tests/replay.rs`, `aggregate.rs`, the unit tests of `crates/engine/src/replay.rs` and `app/ui/src/backend/mockReplay.test.ts`, so the Rust code and the mock's copy cannot drift. Add a case there for every rule change, computed by hand, never with the code under test. |
| `crates/core/src/agent.rs`, `crates/core/tests/fixtures/agent.json` | The anonymized view of a replay session for an agent (ADR 0009): `Anon` (index prices with the session's first price at 100.0000, bar labels, relative volume, rounding of index levels to ticks) and `bar_summary`. The fixture holds hand-computed cases read by `crates/core/tests/agent.rs`; add one for every rule change, never computed with the code under test. |
| `crates/store/src/agent.rs`, `crates/store/migrations/0006_agent_sessions.*.sql` | The table `agent_sessions`: the row an agent's session is written to after every change (cut, commands, flags, `candle_hash`, `updated_at`) and that the app reads. |
| `crates/engine/src/agent.rs`, `crates/engine/src/replay.rs` | The agent side of the engine: `agent_publish` and `agent_end` write the row, `replay_step_until` steps to a candidate bar or a trade exit, `replay_follow`, `replay_unfollow` and `run_follow` show a row read-only in the app (cut moves toward the agent's at the follow speed, hash checked), `FollowEvent`. |
| `crates/mcp/src/agent.rs`, `crates/mcp/src/agent_wire.rs` | `sandchart-mcp --replay-agent`: the `ReplayAgent` server with only the fourteen `replay_*` session tools (the eight of ADR 0009 and the six mark tools), and the inputs and anonymized answers of them. Every answer is built from revealed bars (`session_bars`). Tests in `tests/agent.rs`. User guide: `docs/mcp.md#agent-replay-mode`. |
| `indicators/builtin/setups` | `builtin.setups`: pullback to an EMA and sweep of the recent low, long side only, as markers; the candidate condition of `replay_step` with `until`. |
| `app/ui/src/state/replay.ts`, `app/ui/src/components/ReplayBar.tsx`, `app/ui/src/components/ChartView.tsx` (follow mode) | Watching an agent in the replay UI: `follow`, `disconnect`, `setFollowSpeed`, `agentEvent` and `agentStatus` in the controller, the **Watch agent** button on the picking bar, the read-only bar and the status banner. `backend/mock.ts` has a TEST-ONLY copy for the browser mock. User guide: `docs/replay.md#watching-an-agent`. |
| `crates/core/src/marks.rs`, `crates/store/migrations/0007_agent_session_marks.*.sql` | Session marks (ADR 0010): `Mark` events made at a cut (draw a level, trend or zone, erase, note, indicator on and off), their limits and messages (`check`, `check_all`), `view` (what is on the chart at a cut) and the JSON of a mark, carried in the `.replay` file as version 3 and in the row's `marks` column. In the engine `replay_mark` takes a mark at the cut (async, it assigns the ids), `ReplayState.marks` and `marks_version` carry the view, a follower shows the marks up to its shown cut, and a paced follow holds on a note for `FOLLOW_NOTE_DWELL`; `alert::zone_touch` is the rule of `until.touch` on a zone. In the MCP server the six tools are `replay_indicators`, `replay_indicator_on`, `replay_indicator_off`, `replay_draw`, `replay_erase` and `replay_note` (`crates/mcp/src/agent.rs`, `agent_wire.rs`); `docs/mcp.md` has two ready prompts. |
| `crates/mcp` | The `sandchart-mcp` MCP server (ADR 0006): stdio only, on `rmcp`. `lib.rs` holds the tools (`#[tool_router]` on `Sandchart`), `wire.rs` their inputs (serde + `schemars`, camelCase, `deny_unknown_fields`) and the JSON they return. It opens the app's data folder with `Engine::open_secondary`. Tests in `tests/tools.rs` drive it through an rmcp client over an in-memory pipe against a wiremock Binance. User guide: `docs/mcp.md`. |
| `crates/core/src/settings.rs`, `crates/core/tests/fixtures/settings.json`, `crates/store/migrations/0008_settings.*.sql` | Settings (ADR 0012): the table `SETTINGS` of typed keys with their kinds and defaults, `check`, the reserved prefixes `module.` and `meta.` (`is_reserved`, `module_enabled_key`). Stored as JSON in the table `settings`; only values the user chose are stored. In the engine `settings`, `set_setting` and `import_legacy_settings`; in the UI `src/state/settings.ts` (the one store) and `components/Settings.tsx` (the dialog); `backend/mockSettings.ts` is the TEST-ONLY copy of the table, checked against the fixture. Add a case to the fixture for every key and rule. |
| `crates/core/src/module.rs`, `crates/data/src/modules.rs`, `crates/data/src/net.rs`, `crates/engine/src/modules.rs` | Modules (ADR 0012): `ModuleDef` (id, revision, switch, hosts, sources) in core; the registry `REGISTRY` and `providers` (what a module builds) in data; `Net` and `HostGate`, the only way out to the network; in the engine `Modules` (which are on, their providers, the gate), `Engine::provider` answering `Access::{Provider, CacheOnly, Off}`, `set_module_enabled`, `clear_module_data` and `run_modules` (follows a switch made by another process). The snapshot `crates/data/tests/fixtures/modules.json` is read by `crates/data/tests/modules.rs` and by `app/ui/src/backend/mockModules.test.ts`. In the UI `src/state/modules.ts`, `components/ModuleRow.tsx`; `backend/mockModules.ts` is the TEST-ONLY copy of the registry. |
| `deny.toml` | cargo-deny licence and ban policy. |
| `docs/adr` | Architecture decision records. |

## Commands

Run from the repo root. These are what CI runs.

```sh
# Rust
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo deny check            # needs cargo-deny; CI runs it on Linux

# UI (install once: pnpm --dir app/ui install --frozen-lockfile)
pnpm --dir app/ui build                 # tsc --noEmit + vite build; also creates app/ui/dist
pnpm --dir app/ui exec tsc --noEmit
pnpm --dir app/ui test                  # vitest
pnpm --dir app/ui exec playwright install chromium
pnpm --dir app/ui exec playwright test  # e2e against the mock, serves on port 4173

# Indicators (own workspace; CI also runs these)
cargo build --manifest-path indicators/Cargo.toml --target wasm32-wasip2 --release --locked
cargo fmt --check --manifest-path indicators/Cargo.toml
cargo clippy --manifest-path indicators/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path indicators/Cargo.toml
cargo test -p sandchart-indicator-cli -- --ignored   # new, build, test from the template; needs the network
cargo test --release -p sandchart-indicators --test builtins -- --ignored perf_   # timing budgets

# Desktop bundle (macOS/Linux shell). The bundle ends up in target/release/bundle/
pnpm --dir app/ui tauri build
```

`app/ui/dist` must exist before `cargo clippy` or `cargo test` build the Tauri crate, because `tauri::generate_context!` reads it. Run `pnpm --dir app/ui build` first on a fresh checkout.

The indicator wasm files must exist before any root `cargo build`, `clippy` or `test` too, because `crates/indicators` embeds the built-ins with `include_bytes!`. Build them first with the first command of the indicators block above (CI does, before clippy). `rustup target add wasm32-wasip2` once.

The Tauri CLI must run with `app/` as the current directory; the `tauri` script in `app/ui/package.json` does that with `cd ..` (POSIX only). Release CI and Windows use `node ui/node_modules/@tauri-apps/cli/tauri.js` from `app/`.

## Release

A release is a `vX.Y.Z` tag. The workflow `.github/workflows/release.yml` builds the four bundles, signs the updater files, writes `latest.json` and `SHA256SUMS`, and creates a **draft** release. See [ADR 0003](docs/adr/0003-self-update.md) for why.

- **Secrets.** `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are secrets of the `release` GitHub environment, which deploys only from `v*` tags; the build job names that environment and passes them to the tauri-action step only. That step runs `tauri build`, which would also run `beforeBuildCommand` (npm, Vite) with the secrets in its environment, so the release config clears `beforeBuildCommand`; the UI is built in an earlier step without them. The public key is in `plugins.updater.pubkey` in `app/src-tauri/tauri.conf.json`. The private key and its password live in the owner's password manager; never put them in the repo, a log or a chat.
- **`app/src-tauri/tauri.release.conf.json`** holds `bundle.createUpdaterArtifacts: true` and an empty `build.beforeBuildCommand`, and is passed with `--config` by the release workflow only. A local `tauri build` does not need the key.
- **`scripts/check-version.sh [expected]`** checks that the version is the same in the workspace `Cargo.toml`, `app/src-tauri/tauri.conf.json` and `app/ui/package.json`, and with an argument that it equals it. CI runs it without an argument, the release workflow with the tag minus `v`. Bump all three together.
- **`scripts/updater_manifest.py`** writes `latest.json` from the release files. It exits 1 and writes nothing unless all four platforms (`darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`, `linux-x86_64`) have exactly one file and a non-empty `.sig`. Tests: `python3 -m unittest discover -s scripts -p 'test_*.py'` (CI runs them).

Checklist:

1. Bump the version in the three files (`scripts/check-version.sh` must pass), on a branch, and merge the pull request.
2. Tag the merge commit `vX.Y.Z` and push the tag.
3. Wait for the workflow to finish. It leaves a draft release.
4. Open the draft and check that `latest.json` lists the four platforms, each with a `url` and a `signature`.
5. Publish it as the latest release, not as a pre-release. Installed apps see the update only after this step: `releases/latest` ignores drafts and pre-releases.

If the workflow fails, delete the tag and any draft release, fix the problem, and push the same tag again. Nothing was published. Optional check before tagging that the key and its password work: `echo test > /tmp/x && node app/ui/node_modules/@tauri-apps/cli/tauri.js signer sign -f <key file> -p <password> /tmp/x` (run it from `app/`, with the key kept outside the repo).

## Add a data provider

1. Create `crates/data/src/<name>/mod.rs` and implement `Provider` (see `crates/data/src/lib.rs`): `source()` returns the id used in `InstrumentId::source`; implement `instruments`, `history` and `live`; implement `day_changes` if the source has quotes. Re-export the type from `crates/data/src/lib.rs`.
2. Convert prices and volumes to integer ticks with `parse_scaled` and the instrument's `price_scale` / `qty_scale`. Never go through `f64`. Reject values outside `±(2^53 - 1)` with an error.
3. Take a `Net` (`crates/data/src/net.rs`) in the constructor and make every request and WebSocket connect through it. A provider belongs to a module: follow "Add a module" below to declare its hosts and register it. Nothing changes in the engine, the Tauri shell or the MCP server.
4. Add the display name as `source.<id>` to `app/ui/src/i18n/en.json` and `ru.json`.
5. Tests, the same way as `crates/data/tests/binance_rest.rs` and `binance_ws.rs`: recorded fixtures in `crates/data/tests/fixtures/`, a wiremock server for REST, a local WebSocket server for live data. No test may touch the real network.
6. List every new outgoing host in the "Privacy and network" section of `README.md`, under the module's name; `crates/data/tests/modules.rs` fails until the section equals the registry.

## Add a module

Read ADR 0012 first. A module is a static description plus the code it switches; its code is always compiled in.

1. Declare `pub const MODULE: ModuleDef` next to the code (see `crates/data/src/binance/mod.rs`): an `id` that is never reused, `rev: 1`, `switch: Switch::OptIn` (a test pins the modules that are not opt-in to `binance` and `updates`), every host with its scheme, port, role and purpose, and the `sources` its providers answer for.
2. Add it to `REGISTRY` in `crates/data/src/modules.rs` and build its providers in `providers`, each over `Net::new(gate.clone(), …)`.
3. Update the snapshot `crates/data/tests/fixtures/modules.json` by hand: the module and the hosts of its revision. Adding a host later raises `rev` and adds the new revision's hosts to the snapshot; never edit the hosts of an old revision.
4. Mirror it in `MOCK_REGISTRY` in `app/ui/src/backend/mockModules.ts`; its test compares the copy with the snapshot.
5. Add `module.<id>.title`, `module.<id>.desc`, `module.<id>.off` (what the user is without while it is off) and any new `host.purpose.<purpose>` to `en.json` and `ru.json`; the same test checks both languages.
6. Add the module and its hosts to "Privacy and network" in `README.md`.
7. The first opt-in module also brings what ADR 0012 left for it (decision 12): the consent dialog and `module.<id>.consentRev`.
8. Tests: a request of the module while it is off must not happen (see `crates/engine/tests/modules.rs` and `crates/mcp/tests/tools.rs`).

## Add a built-in indicator

The user-facing guide for writing indicators is `docs/indicators.md`; read it first. A built-in is the same kind of module, compiled into the app.

1. Copy `indicators/builtin/bollinger` to `indicators/builtin/<name>`. In its `Cargo.toml` set `name = "builtin-<name>"`. The workspace picks up `builtin/*` on its own. Set the module id to `builtin.<name>` (the `builtin.` prefix is reserved for the app) and keep `version` equal to the one the other built-ins use; `builtin_ids_and_versions` in `crates/indicators/tests/builtins.rs` asserts it.
2. Use `sandchart_indicator::ta` for the maths. The module must not repaint and must give `NaN` before its first full window.
3. Register it in `crates/indicators/src/builtins.rs`: add `builtin!("builtin.<name>", "builtin_<name>.wasm")` to `BUILTINS` and raise the array length. The file name is the package name with `-` turned into `_`.
4. Add reference values: extend `crates/indicators/tests/fixtures/make_reference.py` with an independent implementation from the textbook definition (standard library only), run it to update `reference.csv`, and add a `<name>_matches_reference` test to `crates/indicators/tests/builtins.rs`. Do not generate the expected numbers with the Rust code under test.
5. Add the same indicator to `MOCK_BUILTINS` in `app/ui/src/backend/mock.ts`, so the browser mock and the Playwright tests list and draw it.
6. Run the indicators block under "Commands", then the root Rust checks. The built-ins together must stay inside the timing budgets (100 ms on 100 000 bars for all ten); the `perf_` tests check it.
7. If the module needs a new `ta` helper, add it to `indicators/sdk/src/ta.rs` with unit tests. That crate is published to users, so keep the helpers small and stable. Do not change a type in `indicator.wit` without a new contract version (see ADR 0002).

## Add a drawing tool

Read ADR 0004 and `docs/drawings.md` first. The chart core has no per-tool code: a tool is data in Rust plus one module in the UI.

1. Add a `DrawingBody` variant in `crates/core/src/drawing.rs` (serde `kind` in snake_case) and its rules in `validate`. Add a case per rule, with the whole message, to `crates/core/tests/fixtures/drawings_invalid.json`, and a valid one to `drawings_valid.json`. Prices are `i64` ticks inside `±(2^53 - 1)`; points are `Anchor { t, p }`, never bar indices.
2. Mirror the type in `app/ui/src/backend/types.ts` (`DrawingBody`) and the same rules in `mockValidateDrawing` in `app/ui/src/backend/mock.ts`, so the browser mock rejects what Rust rejects. `crates/core/tests/drawing.rs` and `mock.test.ts` both run the fixtures, so the two cannot drift.
3. Write `app/ui/src/chart/drawings/tools/<name>.ts` implementing `ToolDef` (placement, `create`, `timeSpan`, `layout`, `paint`, `hitTest`, `touches` for the ⌘-drag selection box, `handles`, `moveBy`, `moveHandle`; optional `grip`, a handle that moves the whole drawing, and `markers`, points shown on a selected drawing that are not handles). Cache a `Path2D` in the geometry; put any text on a `pill` (`label.ts`). Take the icon from Lucide, or draw it in `app/ui/src/icons.tsx` when Lucide has no fitting glyph.
4. Add it to `TOOLS` in `registry.ts`. Pick a free Alt shortcut (`code`, not R or M, which are the ruler and the magnet); `tools.test.ts` checks the shortcuts do not clash. If it has options, add them to `BodyOptions` in `app/ui/src/components/DrawingStyle.tsx`.
5. Add `tools.<name>` (and any other strings) to `en.json` and `ru.json`.
6. Tests: geometry and editing in `app/ui/src/chart/drawings/tools.test.ts`, an end-to-end placement and reload in `app/ui/e2e/drawings.spec.ts`, and a line for the tool in `docs/drawings.md`.

## Add an MCP tool

Read ADR 0006 and `docs/mcp.md` first. A tool is a thin wrapper: the work is in the engine or core, never in `crates/mcp`.

1. Add the input struct to `crates/mcp/src/wire.rs` with `#[serde(rename_all = "camelCase", deny_unknown_fields)]` and `JsonSchema`; doc comments become the schema's descriptions, so keep them to one line. Reuse core types (they derive `JsonSchema` behind the `schema` feature) instead of copying them. Prices go in as ticks with a `priceScale`; outputs add a `<field>Decimal` string next to every tick field.
2. Add a method with `#[tool(description = "...", annotations(read_only_hint = ...))]` to the `#[tool_router] impl Sandchart` in `lib.rs`, returning `ToolResult`. Check every limit and fail with a sentence the agent can act on (`Err(String)`); never fall back to a default silently. Run blocking store calls with `blocking`.
3. The description is read by agents on every session: one or two sentences, what it returns and any limit that matters (alerts: only while the app runs).
4. Tests in `crates/mcp/tests/tools.rs`: the happy path, each validation error with its message, and the tool's name in `TOOLS`. No test may touch the real network.
5. Document the tool with an input table and an example in `docs/mcp.md`.
6. A tool of the agent mode (`crates/mcp/src/agent.rs`) must also pass the leak test in `crates/mcp/tests/agent.rs`: add its calls to the scripts that `no_answer_depends_on_bars_after_the_cut` and `anonymized_answers_hide_symbol_times_and_prices` run, so no answer depends on a bar after the cut and no anonymized answer shows the pair, a time or a real price. A tool that echoes what the agent wrote (a label, a note, a path) must keep it out of the scan that withholds an answer naming the pair (`without_echoed_input` in `agent.rs`), and the file format version is `VERSION` in `crates/core/src/replay.rs`: a change to a mark's JSON is a new version, with a case in `crates/core/tests/fixtures/`.

## Rules

- Commit messages: one short English line saying what was done. No prefix such as `feat:`, no emojis, no trailers.
- Prices and quantities are integers (`i64` ticks) in Rust, storage and IPC. Floats are only for pixel drawing in the UI and inside indicators (ADR 0002). Every tick value sent to the UI must fit in `±(2^53 - 1)`.
- Every new crate inherits `publish.workspace = true` (and the other `.workspace = true` package fields). `cargo deny` accepts path dependencies without versions (`allow-wildcard-paths`) only for unpublished crates.
- UI strings go through `t(key)`. Add every key to both `en.json` and `ru.json`; the i18n test checks parity.
- Allowed dependency licences: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0. A new exception in `deny.toml` needs a reason in a comment.
- Candles are monochrome by default; a coloured preset must pass the rules of `app/ui/src/chart/colorCheck.ts` (ADR 0014). Otherwise colour only in numbers and in indicator series (8-slot palette). Interface icons come from Lucide. Chart-tool icons that Lucide lacks are drawn in `app/ui/src/icons.tsx` on Lucide's 24 px grid with the same stroke, never copied from other products.
- Every outgoing connection goes through `sandchart_data::net::Net`, which asks the `HostGate` before a request, a redirect and a WebSocket connect. `clippy.toml` disallows HTTP clients and sockets elsewhere; an `#[allow]` needs a reason in a comment. A caller of `Engine::provider` handles `Access::Off` and `CacheOnly`: a module that is off answers from the cache or with `EngineError::ModuleOff`, never with a request.
- A preference is a key in `SETTINGS` (`crates/core/src/settings.rs`), read through the settings store. Do not add `localStorage` keys; `sandchart.boot` (theme and language for the first frame) is the only one.
- No exchange API keys, no accounts, no telemetry. The only outgoing hosts are the ones in `README.md`. The update check is the only non-market request; its hosts are in the same list.
- GitHub Actions are pinned to a full commit SHA with the version in a comment.
- Do not copy code, icons or texts from other chart products.
