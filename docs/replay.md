# Replay

Replay walks through history bar by bar, as if it were live: you see a bar, decide, and only then see the next one. You can take paper trades along the way and get their results in R. A session saves to a `.replay` file that anyone can open and get exactly the same trades and numbers, offline. This page covers how to start, the controls, orders and the position, how orders are filled and measured, money, the file, and the limits.

- [Start a replay](#start-a-replay)
- [Controls](#controls)
- [Update interval and timeframes](#update-interval-and-timeframes)
- [Catching up](#catching-up)
- [Shortcuts](#shortcuts)
- [Orders and the position](#orders-and-the-position)
- [Fills and R](#fills-and-r)
- [Money](#money)
- [Results](#results)
- [The .replay file](#the-replay-file)
- [Sharing](#sharing)
- [Watching an agent](#watching-an-agent)
- [Limits](#limits)

## Start a replay

1. Open the pair and timeframe you want to practise on.
2. Click **Replay** in the top bar. A bar under the chart says what to do next.
3. Pick the first bar:
   - **click a bar** on the chart: a line marks the bar under the mouse and dims everything after it. The start is picked when the button comes up; a press that moves 4 px or more pans the chart instead, and the wheel zooms, so you can look for the bar first; or
   - **type a start time**: a UTC date as `YYYY-MM-DD`, with a time `HH:MM` after it if you like (`2026-11-20 13:00`), then Enter or **Start**. The replay starts at the first bar at or after that time; a date alone means midnight UTC, so the first bar of that day. It reads the same in every language and on every system. The time can be anywhere in the history the chart has loaded (it says which span when it is outside); scroll left first to load older bars.

   Esc or the **X** at the right end puts it away without starting.

The chart then shows the bars up to the one you picked, with up to 500 bars of context before it, and nothing after it. A dashed line labelled **Replay** marks where the revealed bars end. Live updates for the pair stop while the replay is open, until it catches up with them (see [Catching up](#catching-up)).

The replay starts at a bar already in the local cache. A pair you just opened has its newest 1000 bars cached; older ones are cached as you scroll back to them. A bar that is still forming cannot be picked: a replay only ever shows closed bars.

No bar after the current one ever reaches the screen. The price scale, the crosshair, the indicators and the outcomes of your position drawings all see only the revealed bars: an SMA ends at the current bar, and a position drawn earlier shows as open until a revealed bar decides it. A drawing whose first point is at or after the end of the current step is hidden (neither drawn nor clickable) until a step reveals that time; on a higher timeframe this holds inside the forming bar too, so a point two hours into a 4h bar stays hidden until the replay has stepped past it. A horizontal line, which has no time, always shows. The watchlist shows a dash and **Replay** instead of the pair's live price and 24 h change until the replay catches up.

## Controls

The replay bar sits centered under the chart, with the results under it:

| Control | What it does |
| --- | --- |
| Select bar ▾ | Start again from another bar: **Pick a bar on the chart** or **Pick a date** (the start time field). With trades not saved yet it asks first, since a new start drops them (see below). The chart stays where the replay stopped and shows its bars up to the cut, never a later one, so you pick near that point; for an older start, exit and press Replay again. Cancelling the pick (X or Esc) brings the live chart back. |
| Play / Pause | Reveals one step after another at the chosen speed. |
| Step | Reveals the next step. |
| 1x 2x 3x 5x 10x | Speed of Play, in steps per second. |
| Update interval ▾ | The step: how much each Step reveals (see below). |
| Jump to real time | Steps to the newest closed bar at once; the replay then has caught up (see below). |
| Date and time | Where the replay stands: the close of the last revealed bar of the update interval, in UTC. |
| Buy | Opens the order ticket for a buy (see [Orders and the position](#orders-and-the-position)). |
| Sell | Opens the order ticket for a sell. |
| Close position | Closes the whole position at the close of the current step and cancels the pending orders. |
| Save | Saves the session as a `.replay` file. |
| Open | Opens a `.replay` file. |
| X | Ends the replay and goes back to the live chart; with trades not saved yet it asks first. |

The round **+** at the left edge of the crosshair's price label opens a menu there too: **Buy limit <price>** and **Sell limit <price>**, which open the ticket with the limit price you point at, and **Draw horizontal line at <price>**. It has no alert item, since a replay's prices are from the past. Buy and Sell are off once the replay has caught up ("Real time reached").

A control that is off says why in its tooltip: Close position while there is no position. The status at the right end of the bar ("End of data", "Real time reached", newer bars that failed to load, with the reason in the tooltip) has room of its own, so the bar never shifts when it appears.

Play stops by itself at the newest bar ("End of data"), when an action fails, and when the window is hidden or minimised. There is no step back: to try again, pick the same bar with **Select bar**.

Opening another pair ends the replay. Another timeframe does not (see below).

Select bar, X and opening another pair drop the replay's trades. When it has trades that are not in a file saved (or opened) as the replay stands now, a question opens over the bar first: **Cancel** keeps the replay (and the pair: the other one does not open), **Discard** goes on without saving, and **Save first** saves the file, then goes on; closing the save panel without saving keeps the replay. Esc answers Cancel.

## Update interval and timeframes

A replay steps one timeframe, its **update interval**: each step reveals one candle of it. It starts as the chart's timeframe. The dropdown offers the timeframes the chart can be built from: the chart's own and the lower ones whose bars line up with it (a 4h chart offers 1m, 3m, 5m, 15m, 30m, 1h, 2h and 4h; 5m is not offered while the replay steps 3m candles, since their bars do not line up). A higher one than the current interval is offered only where the replay stands on its boundary; otherwise it is grayed out with the time to step to first. The app's engine may still refuse one, for instance 1m over a span longer than 138 days; its message shows above the chart and the interval stays as it was.

Changing the interval keeps the trades and the point the replay has reached. The commands are played again on the new candles, so a result can change: a 1h candle that touched both the stop and the take counts as a stop, while its 15m candles may show which came first.

Switch the chart's timeframe at any time:

- **A higher timeframe** (4h while stepping 1h) shows bars built from the revealed candles. The last one is still forming and grows with each step, as a live bar does. When the loaded candles start inside a bar of that timeframe (the oldest 4h bar has only its last hours), that bar is left out rather than shown with a wrong open and range.
- **A lower timeframe** (15m while stepping 1h) changes the update interval to it first, then shows it.
- Trades and results stay either way. A timeframe the replay cannot build (3d, or 1w from 3d) is refused with a message and the chart stays where it was.

### Catching up

Steps do not stop at the bars that were cached when the replay began: when the last of them is revealed, the app loads the bars that have closed since (from the cache, else from the exchange; those that join the cached bars are stored in the cache). If they cannot be loaded (no connection, for instance), a notice says so in the replay bar; the replay stays where it is and the next step tries again. When no newer closed bar exists, the replay has **caught up with real time**, and the backtest ends there:

- the point it reached is kept as the catch-up time and does not move again; trades and results count the bars up to it only;
- a trade still open then is **not finished at real time**: it stays in the trades list with its R at that moment, and like an open trade it does not count in the results;
- Play, Step, Jump to real time, Buy, Sell and Close position are off ("Real time reached"); Select bar, Save, Open and X still work;
- the chart shows live data again, for display only: new bars appear, but they move no trade; drawings after the catch-up time show again, and so does the pair's quote in the watchlist;
- **Save** writes the session up to the catch-up time, without live bars, so the file gives the same results anywhere. Opening it shows the same finished backtest.

Changing the timeframe or the update interval keeps a caught-up replay finished. An opened file never loads newer bars: it ends at its last bar.

## Shortcuts

| Keys | What |
| --- | --- |
| → | Step; held down, it steps as fast as the bars come |
| Space | Play or pause |
| Shift+B | Open the buy ticket |
| Shift+S | Open the sell ticket |
| Shift+C | Close the position |
| ? | The list of every keyboard shortcut of the app |
| Esc | Cancel picking a start, close a dropdown, or answer Cancel to the question before trades are dropped |

The replay keys never use Alt, so they do not clash with the drawing tools (Alt plus a letter). They do nothing while you type in a text field. Space on a control you reached with Tab presses that control instead.

## Orders and the position

**Buy** and **Sell** open a small order ticket. A right click on the chart at a price offers **Buy limit** and **Sell limit** at that price. The ticket has:

- **Market** or **Limit**. A market order fills at the close of the current step. A limit order waits at its price and is checked from the next bar on.
- **Quantity** or **Amount** in the quote asset (the swap button changes which one you type; the choice is remembered). Until you type over it, the size risks about 1 % of the balance to the stop, as far as the free funds buy.
- A size slider under it, from 0 to 100 % with marks at 25, 50, 75 and 100 (click a mark, drag, or use the arrow keys, Page Up and Page Down, Home and End). For an order that opens or adds, 100 % is the most the free funds buy at the order's price (the limit price, or the close for a market order) with the fee; for a reduce, it is the whole position. Moving it sets the size in the unit you type in; typing a size moves it.
- A size the ticket cannot place is marked red with the reason under it, and **Place** is off: an order that opens or adds whose value plus fee is more than the free funds ("Not enough funds: needs …, … available"), or a reduce larger than the position.
- **Stop** and **Take**, only while there is no position. The stop is 1.5 % away and the take at 2 R by default; the take can be left empty. They become the stop and take of the position when the order fills.
- A line with the risk to the stop (in money and as a percent of the balance), the fee and the free funds. The engine checks the order again; if it refuses, its reason shows in the ticket above **Place** and above the chart, until you change the order.

**One position.** There is one position at a time, long or short. An order in its direction **adds** to it: the average entry is recomputed and the size grows. An order against it **reduces** it, and never past zero: a market order larger than the position is refused, and a limit order fills at most what is left. **Close position** closes all of it.

**One stop for the whole position.** It is required while the position is open, and you can move it but not remove it. It applies to everything you hold, including what an added order brings in. An order that adds does not take its own stop or take; the position's stay. Drag the stop or take line, or its label, to move it; with no take on the position, drag one out of the entry line; the change is sent when you release the mouse and applies from the next bar. A level cannot be dragged across the current close. Moving the stop is what the engine calls *protect*: moving it away from the entry makes the risk bigger, and 1 R grows with it (see [Fills and R](#fills-and-r)).

**Pending orders** are dashed lines with their type, quantity and a cross that cancels them. Drag one to change its price. While there is no position you can hold several limit orders to enter; the first one that fills opens the position with its stop and take, and the others then work as adds.

**Auto-cancel.** The app cancels pending orders for you and says so in a message:

- When the position closes (stop, take, a reduce to zero, or Close position), every pending order is cancelled.
- A limit to add at or beyond the stop is cancelled when the stop is moved there or the position opens with such a stop. Placing one is refused. It could fill only together with the stop.

On the chart the position is a line at its average entry with its size, its P&L and its R (the same numbers as in the results), a cross to close it, and the stop and take lines. Fills are marked on the bars. A position without a take has no take line.

## Fills and R

All of this is worked out by the engine from the bars and your commands, bar by bar. When a bar could have gone either way, the result is the worse one for you (for a short, the mirror image).

- **Market** orders fill at the close of the current bar.
- **Limit orders** are checked from the next bar on. A buy limit fills when the bar's low reaches its price, at its price, or at the bar's open when the bar opens below it (a gap). Several fill from the highest down.
- **The stop** is checked after the adds, with the position as it stands including what just filled. A long is stopped when the low reaches the stop; it fills at the stop, or at the open when the bar opens below it. So a limit that fills on a bar whose low is also below the stop is stopped on the same bar.
- **The take and limits that reduce** are checked only when the stop did not fire and nothing was bought or added on that bar. If the bar added to the position, they wait for the next bar, since one bar cannot say whether the high or the low came first.
- **A bar that touches both the stop and the take counts as a stop**, marked "?" on the chart. Replay on a lower timeframe to see the order.
- **Moving the stop or take** applies from the next bar.
- A fill at a price of zero or less is never allowed.

**R** is the result in units of the biggest risk. The risk at a moment is the size times the distance from the average entry to the stop. **1 R is the largest risk the position has had** from its first fill on. Adding to the position raises it; moving the stop to the entry or selling a part does not lower it. The R of a trade is its net P&L (fees included) divided by 1 R. A trade here is the path from no position to no position, however many orders it took.

Example: 1 BTC at 77 200 with the stop at 76 000 risks 1 200. An add of 1 BTC at 76 300 makes the average 76 750 and the risk 2 × 750 = 1 500, so 1 R = 1 500. Moving the stop to break-even does not make it smaller.

If a fill is at or through the stop (the bar gaps over it), the risk at the fill would be zero or less, so 1 R is taken from the order's price instead of the fill price. A limit at 77 000 with the stop at 76 000 that opens a bar at 75 500 fills at 75 500 and is stopped on the same bar at 75 500; its 1 R is 1 000 times the size, and the R is about the loss over that.

Dragging the stop away from the entry raises 1 R, so the same trade then shows a smaller R. That is intended.

## Money

A session has a **starting balance** (10 000 in the quote asset by default, for example USDT) and a **fee** in percent of the value of every fill (0.1 % by default, as on Binance spot; market and limit pay the same). Both are set in the money row of the results panel and in the start step. **They are fixed after the first order**: changing them later would make the first orders larger than the funds. Open a new replay to try other values.

- **Funds.** An order that opens or adds is refused when its value plus its fee is more than the free funds: the cash minus what the position and the pending orders hold (for a short, the pending sells). There is no leverage or margin. Reducing orders hold nothing. A file is never refused for this: an order beyond the funds in a file shows as a balance below zero.
- **P&L** of a trade is its profit or loss on every part sold, minus every fee. It is shown net of fees. Fees are exact inside the engine and rounded once for a trade, so the fees of single fills may not add up to the trade's fee to the last tick.
- **Closed P&L** counts closed trades. **Open P&L** is the open position marked to the close of the last revealed bar, and it is not in the closed numbers or the R statistics.
- **Return** is the closed P&L over the starting balance. **Balance** is the starting balance plus the closed P&L. **Drawdown** is the deepest fall of the balance after a closed trade below its peak, in money and in percent of the peak.

## Results

The panel under the replay bar shows a row of numbers over the closed trades, a money row below it, and then every trade, newest first: its side, when it was entered and the average entry, its largest size, the number of fills, when it was exited and the average exit, how it ended (take, stop, closed, still open, not finished at real time), its P&L, its fees and its R. The money row is shown while the panel is open; it also holds the balance and fee fields. The times are when the fills happened, the close time of the bar each one filled on (a stop or take inside a bar shows that bar's close), in UTC to the minute; they read the same on every timeframe and update interval, though an exit can move when a finer interval shows the stop or take was hit earlier. The columns keep their widths, and the list scrolls. The panel stays folded to its row until the first trade; after that the arrow on **Results** folds and unfolds it, and the app remembers that. The numbers:

| | |
| --- | --- |
| Trades | Closed trades. |
| Win rate | Trades with R above 0, over all trades. |
| Total R | The sum of R. |
| Average R | Total R over the number of trades. |
| Profit factor | The sum of winning R over the sum of losing R; "—" while there is no losing trade. |
| Max drawdown | The deepest fall of the running total R below its highest point. |
| Losing streak | The longest run of losing trades in a row. |
| Open trade | The open trade's R marked to the current close, the same R as on the position line. It does not count in the numbers above, nor does a trade not finished at real time. |

The money row: Closed P&L, Open P&L, Return, Fees, Balance and Drawdown (see [Money](#money)).

All results are worked out by the app's engine, from the bars and the commands you gave. Numbers are colored only by their sign.

## The .replay file

**Save** asks where to put the file. It is plain JSON, one candle and one command per line, so two files compare well in a diff. It holds:

- the format version: 2, 3 when the session has marks (below), or 4 when it has orders or a changed account (below);
- the pair (source, symbol, base and quote asset, price and quantity decimals) and the base timeframe, the one the replay steps;
- the candles: the context before the start and every revealed bar, as whole numbers in the pair's tick and lot size. The app saves **no bar after the current one**;
- the start and the cut as times: the close time of the first replayed bar and of the current one;
- for a replay that caught up with real time, the catch-up time (`caughtUpAt`), which is the cut; such a file has no bar after it;
- every command you gave, in order, each with the time it was given (the close time of the then current bar): order (side, market or limit, quantity, price, stop, take), cancel, modify (a limit's price or quantity), protect (the new stop or take) and close; files before version 4 hold open, edit and close;
- the account: the starting balance and the fee (version 4 only);
- a SHA-256 hash of the candles. It covers the candles only, not the pair, the timeframe, the times or the commands.

Files saved by earlier versions (format 1, which counted bars by index) still open and give the same trades; saving one again writes format 2.

**Version 4.** A new session is always saved as version 4: its account (10 000 and a 0.1 % fee by default) is not the legacy one (10 000, no fee), and Buy and Sell now send orders. A file is written as version 2 or 3 only when it has the legacy account and only legacy commands (open, edit, close), which is what old files and agent sessions are, and those open in older releases. A version 4 file is refused by older releases (`made by a newer Sandchart`). Files of versions 1 to 3 open here with a balance of 10 000 and no fee: `open` becomes a market order with its stop and take, `edit` moves the stop or take, and the size is the balance divided by the entry price. **R of an old file does not change.** In particular a stop widened by an old `edit` does not raise 1 R, while moving the stop away with the new tools does. The money of an old file is derived from that size. A file with prices of zero or less, or with money beyond ±(2^53 − 1) (a very small tick or an extreme gap), is refused; such a file may have opened before.

**Marks.** A replay an agent marked (see [Watching an agent](#watching-an-agent)) is saved as **version 3**: version 2 plus `"marks"`, a list of the agent's drawings, erasures, notes and indicators, each with the bar it was made on. A replay without marks is still saved as version 2, which Sandchart 0.5.0 opens too. Version 3 is written only when there are marks, and older versions of the app refuse it (`made by a newer Sandchart`). An opened file sits at its cut and cannot be stepped, so it shows the marks as they stood at its last bar, read-only: the drawings still on there (an erased one does not appear), the indicators still on, and every note in the Notes list. On a pair whose tick size grew since, a zone that would round to one price is kept one tick tall. The marks are checked like the rest of the file (their limits, and that each one sits on a bar of the file); a file whose marks are wrong is refused. The hash still covers the candles only. **The trades and the statistics never depend on marks**: the file gives the same results with or without them.

It holds no results. **Open** reads the file, checks its version, its limits, that every candle opens on its timeframe's grid (an hourly candle on the hour) and closes before 2^53 − 1 ms, and the hash of its candles, and plays the commands again to get the trades and statistics. A file that fails a check is refused, and the replay you had open stays as it was. A strip above the chart says what is wrong in plain words (not a Sandchart replay file, made by a newer Sandchart, or damaged or edited), with the exact reason in its tooltip; × closes it. An opened file switches the chart to its pair and timeframe, and since it has no bar after its current one, it cannot be stepped further.

## Sharing

Send the `.replay` file. Whoever opens it gets the same chart, the same trades and the same numbers, on any computer, without a network connection and without the pair being cached: the file carries its own candles. The hash catches a file whose candles were damaged or changed; an edited command or pair is not caught, since the hash covers the candles only. It is a check, not a signature, so it proves nothing about who made the file.

## Watching an agent

An AI agent can trade a replay through the [MCP server](mcp.md#agent-replay-mode) (`sandchart-mcp --replay-agent`). The app shows that session as it goes, read-only: the bars appear, trades open and close, and the results update. You only watch; the agent trades.

1. Start the agent. The server writes its session to the same local database the app uses, so the app and the agent can run in any order.
2. Click **Replay** in the top bar. When an agent session is active, **Watch agent** appears at the end of the bar, after **Open**. While the bar waits for you to pick a start, it looks for agent sessions every few seconds (and when the window comes back to the front), so an agent started after you clicked Replay shows up within a few seconds.
3. Click **Watch agent**. With several active sessions the button opens a list: pair, timeframe, where each replay stands (its date and time) and when it last changed. Pick one.

The chart switches to the session's pair and timeframe and shows the replay as the agent has it. The bar changes to a read-only one:

| Control | What it does |
| --- | --- |
| Agent · BTCUSDT 1h | Says this replay follows an agent's session, with its pair and base timeframe. The agent trades, you watch. |
| 1x 2x 5x 10x, Live | How fast the shown point moves toward the agent's: 1, 2, 5 or 10 bars per second, or **Live**, which shows each new bar of the agent at once. It starts at 5x: the first view shows the agent's bar at once, and its later steps (often tens of bars at a time) play bar by bar instead of jumping. The agent never waits for it. Once a finished session is shown to its end, the picker is off. Paused, it shows the speed you picked, which play goes on at. |
| Date and time | Where the replay stands: the close of the last revealed bar, in UTC. |
| −26 bars | How many bars the shown point is behind the agent's newest one (−1 bar for one). Empty when it has caught up. |
| Save | Saves the session as a `.replay` file. |
| Step back, Play/Pause, Step forward | Move the shown bar yourself (see **Reviewing a session** below). |
| Go live | Goes to the agent's newest bar and follows it on from there, at the speed you picked. In a review it reads **To the end** and goes to the session's last bar. |
| Disconnect | Stops following. The session stays on screen as a review, paused at the agent's last cut that matched this cache (see below); it is the agent's, so it never gets Buy, Sell or Step: save it or end it with X. |

The bar has no Buy, Sell or Close position, and the replay takes no commands while it follows; its step and play buttons move only the shown bar, and only the watch keys work (see **Keys** below). No key works while a dialog, a menu or a confirmation is open. The results panel works as in a manual replay. In a narrow window the bar's buttons show only their icons (the names are in their tooltips), and the mode reads just **Agent** or **Review**.

Timeframes above the agent's step (4h or 1D while it steps 1h) show the same session aggregated. A lower one would change the agent's step, so it is not available: the chart stays on its timeframe and a strip says so.

Clicking another pair (in the watchlist, the search or the alerts) or the **Replay** button in the top bar asks **Stop watching the agent's session?** first. **Stop watching** goes on; Cancel or Esc keeps watching. The agent's session is not affected: you can watch it again from Replay.

If you pan the chart back in time while watching, it stays where you put it and new bars do not pull it along. Drag back to the newest bar to follow them again.

One strip at a time above the chart says what is happening with the session:

- **The agent finished the session** (a neutral note, not a warning): the agent ended it. What you see is its final state.
- **No update from the agent for a minute**: the session is active but has not changed for 60 seconds, for instance because the agent is stopped or waiting. While the chart is still playing toward the agent's newest bar, it waits until it gets there.
- **Cannot show the agent's session: this app's candles differ from the agent's. Disconnect and watch again.**: the app's cached candles are not the ones the agent traded on, so it shows an error instead of numbers from other candles. The chart jumps to the last state that matched and stays there. Any other problem shows as **Cannot show the agent's session** followed by the engine's words.

The next news from the agent replaces a message shown before it, such as the one about a lower timeframe.

### What the agent marks

Besides trades, an agent can draw, write notes and switch indicators on (see [Marks](mcp.md#marks-drawings-notes-and-indicators)). You see them on the chart as it goes. They are read-only and belong to the replay; they do not touch your own drawings or indicators.

- **Levels, trend lines and zones** are drawn dashed, all in one colour that is not the default drawing colour, each with its label if it has one (a level's label sits at the right edge, a trend line's or a zone's near its later point; a label moves along its line rather than cover the replay's own labels, and none is drawn over the legend). A level starts at the bar where the agent drew it and runs to the right, and its price is tagged on the price scale in the same colour. A zone is a shaded rectangle. Hovering one says **Agent's drawing · read-only** with its label. They cannot be selected, moved, styled or deleted, a click on one selects nothing, they are not saved with your drawings, and they do not appear on the pair's chart outside the replay. **Hide all drawings** (the eye under the drawing tools) hides the agent's drawings too, but not its notes.
- **Notes** show in three places: a small diamond under the bar the notes are on (hover it to read every note of that bar, oldest first, each with its time); the newest note under the chart, with its time, in up to three lines (the full text is in its tooltip); and the full list under **Notes** in the results panel. The panel's header has a **Trades | Notes** toggle once the session has a note. Which list it opens on is decided once, when the session's marks are first read: Notes if it has notes and no trades then, else Trades; after that only you change it. The list is a journal: oldest first, each note with its whole text, up to 40% of the window high. At its end it follows new notes; scrolled back, it stays where you are and a **New notes ↓** row takes you to the end. With more than 200 notes, a row at the top shows older ones. A click on a row marks it (the row is selected, the bar's marker is ringed and the bar has a vertical line) until you pick another note or leave the list; while watching or reviewing it also shows the session at that bar (see **Jump to a note** below), and in an opened file it scrolls the chart there.
- **Indicators the agent switched on** appear in the legend with an **Agent** tag, next to yours, computed over the revealed bars. They have no settings, hide or remove buttons. They stay after **Disconnect** and go when the replay closes. Your own indicators stay as they are and are not changed.
- **Marks come in step with the bars.** A mark shows only when the view reaches the bar where the agent made it, and an erased drawing disappears at the bar where it was erased; stepping or playing a replay never shows a mark early. A paced view (1x, 2x, 5x or 10x) holds for about 2 seconds on every bar that has a note, so it can be read; with many notes, 10x is therefore not much faster than 5x. **Go live** skips the holds.
- **Waiting for the agent.** When the shown point is the agent's newest one and the session is still active, the bar says **waiting for the agent** where the lag (−26 bars) was: everything the agent did is shown, and the next bar comes when it steps.

The results are the same simulation as a manual replay, with the agent's commands in order, so a `.replay` file saved from a watched session (or by the agent with `replay_save`) opens with the same trades and numbers, and with the same marks (the file is version 3 when there are any). In an anonymized session the agent sees index prices and bar numbers; you see the real chart.

### Reviewing a session

You can look back at any moment of a session while watching it, and play a finished one again from its start, like a recording. The app shows exactly what was there at that bar: the bars, the trades, the agent's drawings, notes and indicators as they stood then.

- **Pause, step and play.** The watch bar has step back, play or pause, and step forward; a step or a jump pauses. While paused the agent goes on: the bar says **paused** with the lag (−6 bars), and a strip above the chart says **Showing <time> — the agent is 6 bars ahead** ("1 bar ahead" for one). The strip stays while watching, reading **the agent's newest bar** when caught up, so nothing shifts as bars come. **Go live** on the bar or the strip goes to the agent's newest bar and on, at the speed you picked.
- **Jump to a note.** A click on a note in the **Notes** list, or on a note's diamond on the chart, shows the session at that note's bar: later bars, trades and drawings are not there, the note's row and diamond are marked, and the strip says how far the newest bar is. The lists show what existed at that bar.
- **Review from start.** An opened `.replay` file at its last bar, or a replay that reached its end, has a **Review from start** button (a clock with an arrow, with its name when the bar has room) at the right of the replay bar. It shows the session from its first bar, paused; play it at 1x to 10x (notes hold about 2 seconds, as when watching), step through it, or jump to its notes. **To the end** goes to its last bar; **Close review** brings the whole session back as it was opened.
- **After Disconnect** the agent's session stays in review at its last bar, with the same controls; it has no Close review, since it is not yours to trade: save it or end it with X. Leaving a review (another pair, the Replay button) asks first only when it is your own session with trades not saved yet, as leaving that replay would; an agent's session or an opened file asks nothing.
- **Your own live session.** Reviewing your own replay that caught up with live data holds that pair's live updates and alerts back while you are sought back.
- **Keys** on the watch bar: Space plays or pauses, ← and → step one bar, End goes to the newest bar. No other replay key works there.
- **Save** always writes the whole session, wherever the view is.

## Limits

- 3d is stepped only on its own: it is never built from lower bars, and no lower interval is offered on a 3d chart.
- A file holds at most 200 000 candles and 10 000 commands, and is at most 32 MiB.
- No step back in your own replay (a review can step back). One position at a time, long or short. No stop orders to enter, no OCO, no trailing stop, no leverage or margin, no slippage and no partial fills by volume. The fee is one rate for every fill.
- A replay starts only at a cached, closed bar. It plays up to the newest closed bar, loading the ones that closed after it began, and the backtest ends there (see [Catching up](#catching-up)).
