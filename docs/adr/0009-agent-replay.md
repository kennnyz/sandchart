# ADR 0009: Replay sessions driven by an agent

Date: 2026-11-28. Status: accepted (owner decision, 2026-11-28). Builds on [ADR 0006](0006-mcp-server.md) and [ADR 0008](0008-replay-timeframes.md).

## Context

The owner wants an AI agent to trade a replay the way a discretionary trader does: look at the revealed bars, decide, open and close paper trades, and watch the session in the app as it goes (bars appear one by one, trades open and close, the results in R update). The agent must never see a bar after the cut, the results must come from the same simulation as a manual replay, and the session must save to a `.replay` file that opens in the app with the same numbers. No new network host, no port and no HTTP server in the app (ADR 0006). The priorities stay reliability first, then speed and low resource use, then minimalism.

Today the replay session lives in the memory of one process (`Shared.replay`), the MCP server is a second process on the same engine and SQLite file, the app notices another process's commits through `PRAGMA data_version`, and newer candles a session needs are loaded from the provider into memory only. The existing MCP tools (`get_candles`, `compute_indicator`, `position_outcome`, `run_replay`) read the whole cache, which holds bars after any cut.

## Decision

1. **The MCP server owns an agent's session; the app only watches it.** `sandchart-mcp` runs the session in its own engine with the existing `replay_*` methods. After every change (begin, step, command, catch-up, end) it writes the session's row to a new table; the app reads it. One writer, no port, and a session runs with the app closed.
2. **A restricted server mode, `sandchart-mcp --replay-agent`,** registers only the session tools. The tools that read the whole cache do not exist in it, so no client setting is needed for the no-future guarantee. Every answer is built from the session's revealed bars (`replay_bars`), and indicator values in answers are computed over those bars. A test runs the same session over two caches that are equal up to the cut and differ after it (nothing, or a thousand random bars) and asserts every answer is byte-for-byte equal.
3. **Tools:** `replay_begin` (pair, base, start, `anonymize`, `allowShort`), `replay_step` (`n`, or `until` a condition, capped by `maxBars`), `replay_open_trade` / `replay_edit_trade` / `replay_close_trade`, `replay_status` (trades, statistics, a text summary of the last N bars, indicator values, nearest drawing levels), `replay_save` (a `.replay` file at a path the user names), `replay_end`. Prices go out as ticks and decimal strings as in ADR 0006.
4. **Candles are shared through the cache.** `replay_begin` first stores the pair's closed base candles from the start up to now in the cache (the same paging as `get_candles`), so the session loads newer candles from the cache only and the app can rebuild it from its own cache.
5. **Table `agent_sessions` (migration `0006`):** id, source, symbol, price scale, base, start, cut, `caught_up_at`, flags, commands as JSON, the sha256 of the revealed base candles from the one that closes at the start through the cut (`candle_hash`; the context before the start is left out, so caches with more or less history match), `updated_at`. A row is a few kilobytes, so writing it on every step is cheap.
6. **The app's watch mode** reads `data_version` every 250 ms while it follows a session and not at all otherwise; when it changed and the row's `updated_at` did too, it rebuilds the session from its cache and the row, checks `candle_hash`, and shows it through the existing replay view, read-only. A hash mismatch is shown as an error, never as numbers from other candles. The view animates up to the newest cut at a chosen speed; the agent never waits for it.
7. **Candidate bars.** `until` stops on the first newly revealed base bar where an indicator module puts a marker (optionally of given shapes) or the price touches a drawing's level (`alert::Level::at`, the alert rule). A step always stops when the open trade exits and at `maxBars`. The built-in conditions (pullback to an EMA, sweep of the N-bar low) ship as one built-in indicator module, so the core gains no condition code and users add their own with the indicator SDK.
8. **Anonymization at the MCP boundary only.** With `anonymize`, the symbol becomes `ASSET`, times become a bar number with weekday and UTC hour, prices an index where the first price of the session is 100.00, and volumes are divided by the context's mean volume. Stop and take come in as index values and are converted to real ticks, the stop rounded away from the entry; the answer states the values applied. The engine and the `.replay` file stay in real ticks.
9. **Shorts in agent sessions** are refused unless `allowShort` was set at `replay_begin`; the flag cannot change during a session.
10. **Who runs the agent loop is outside the app.** Docs show a headless Claude Code run limited to this server (`--strict-mcp-config`, `--tools ""`, `--allowedTools "mcp__sandchart__replay_*"`, `--max-turns`). A separate runner for OpenAI-compatible APIs (OpenRouter, local models) is a later decision.
11. **Later phases:** `get_examples` (the owner's position and note drawings on a separate span, as entry or skip with the bars around them; the examples' span may not overlap the session's) and `replay_snapshot` (a PNG of revealed bars only, drawn with tiny-skia).

## Alternatives considered

- **The app owns the session and the MCP server sends commands through a queue table.** Works only while the app runs, and every agent step waits for the other process to poll.
- **A socket or HTTP server in the app.** A port and a token, rejected in ADR 0006.
- **The whole `.replay` file in the table on every step.** No new viewer logic, but about 100 KB per step at 4h over half a year and megabytes at 1m.
- **Built-in candidate conditions in core.** Quicker, but every new condition changes the core, the schema and the docs.
- **Restricting tools with client settings only.** Every client spells it differently and a missing flag would leak future bars.
- **A built-in OpenRouter loop now.** A new outgoing host, an HTTP client and a token store, for a demo that Claude Code gives without code.

## Consequences

- The schema goes to version 6; older releases refuse the newer file.
- A session's pair gets its candles from the start to now in the cache, which costs disk space like browsing that span would.
- The no-future guarantee holds only for the restricted mode. An agent with a shell or file access can read the SQLite file, which holds later bars; the docs say so.
- Anonymization hides the symbol and the dates, not the shape: a well-known crash stays recognizable. Sessions meant to measure skill should use spans after the model's training cutoff.
