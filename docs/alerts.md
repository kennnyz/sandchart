# Alerts

An alert tells you when the price reaches a level: a price you pick, or a line you drew (a horizontal line or ray, a trend line, or an edge of a channel). When it fires, Sandchart plays a short sound, shows a notification of your operating system and a message at the top of the window, and marks the alert in the alerts panel. This page covers the kinds of alerts, how to set them, exactly when they fire, and the limits.

- [Kinds](#kinds)
- [Set an alert](#set-an-alert)
- [On the chart](#on-the-chart)
- [The alerts panel](#the-alerts-panel)
- [When an alert fires](#when-an-alert-fires)
- [Trend lines](#trend-lines)
- [Channels and horizontal rays](#channels-and-horizontal-rays)
- [Lines on the log scale](#lines-on-the-log-scale)
- [Sound](#sound)
- [Only while the app runs](#only-while-the-app-runs)
- [Limits](#limits)
- [Privacy](#privacy)

## Kinds

| Kind | Watches |
| --- | --- |
| Price alert | A fixed price of a pair. |
| Line alert | A horizontal line or ray, a trend line (also a ray or an extended line) or a parallel channel on the chart: right-click it and pick **Add alert** (a cross either way, at once), or set it with a direction in its style popover. Move the line and the alert follows it. Delete the line and its alert is deleted too; a question asks first, because undo brings back the line but not its alert. A line hidden from its context menu keeps its alert. |

Each alert has a direction:

| Direction | Fires when the price |
| --- | --- |
| Cross | moves through the level either way |
| Above | comes from below the level up to it or past it |
| Below | comes from above the level down to it or past it |

On a channel the directions name its edges: **Upper edge** (Above, on the upper line), **Lower edge** (Below, on the lower line) and **Either edge** (Cross, on both lines). Vertical lines, rectangles, Fibonacci levels, text labels and the other drawings have no alerts.

## Set an alert

- **Price alert:** point at a price on the chart and press **Alt+A** (⌥A on a Mac). The alert is set at the price under the crosshair, direction Cross, on the pair the chart shows. Not during a [replay](replay.md): its prices are from the past.
- **From the + on the price axis:** while the mouse is over the price plot, a small round **+** sits at the left edge of the crosshair's price label. Move along the row to it and click: a menu opens at that price with **Add alert on <pair> at <price>** (the same alert as Alt+A) and **Draw horizontal line at <price>** (a line at exactly that price, without an alert). The click neither pans the chart nor places a drawing of the tool you have picked. Arrow keys move between the items, Enter picks one, Esc or a click outside closes the menu. In a replay the menu offers Buy and Sell instead of the alert (see [Replay](replay.md#controls)).
- **Line alert:** double-click a line or a channel (or select it and press Enter) to open its style. In the **Alert** row pick the direction and press **Set**. While it is set, the same row changes its direction (which arms it again) or **Remove**s it.

The first alert you create may make your operating system ask whether Sandchart may show notifications. Allow it to get notifications outside the window; the message in the window and the panel work either way.

## On the chart

Every active price alert of the pair on the chart shows as a thin dashed amber line at its price (apart from the gray last-price line), with a bell tag and the price on the price axis. Click the line to pick the alert in the alerts panel. Drag it up or down to move the alert: when you let go, the same alert is set again at the new price (armed, with its direction); if that is refused, the line goes back and the reason shows above the chart. Right-click it (Ctrl-click on a Mac) for its menu: **Remove alert** deletes it, as × in the panel does. Where a drawing lies over the line, the right click opens the drawing's menu instead. A fired alert has no line; a line alert is its own line. During a replay the levels are hidden.

## The alerts panel

The panel under the watchlist lists every alert, newest first: the pair, the direction (after the kind of drawing for a line alert of the pair on the chart, such as **Horizontal ray · Cross**), the level and the state, **Active** or when and at what price it fired. A click on an alert opens its pair on the chart. A line alert of the pair on the chart shows the line's price now (a trend line's where it is at this moment, and it follows the line when you move it); one of another pair, or of a trend line that does not reach the present, shows **Line**. A channel's alert shows the price of the edge it watches, or both edges, low to high, for either edge. The notification of a fired channel alert names the edge it reached. On the chart, a line with an active alert carries a bell tag: a horizontal line's or ray's on its price label, a trend line's at its right end or where it meets the price axis, a channel's on its upper edge.

- An alert that fired is highlighted until you look at it: click it, or close its message.
- The arrow button arms a fired alert again. It then waits for the next time the price reaches the level.
- × deletes an alert.

The panel hides together with the watchlist.

## When an alert fires

Sandchart receives the price of every pair with an active alert about once a second. Between two updates it checks whether the price reached the level:

- the latest price is at or past the level, or
- the bar's high (or low) went past the level since the previous update: a short spike through the level fires even if the price is back on the other side when the update arrives, or
- a new bar opened on the other side of the level, for example after a gap or after the connection was down for a while.

The previous price must have been on the other side: an Above alert set while the price is already above the level waits until the price goes below it and comes back. The first update after an alert is set only records where the price is.

An alert fires once and then turns inactive. The message says the price when it fired: the latest price if it is past the level, or the level itself if only a wick reached it. Arm it again from the panel to wait for the next time.

While a pair is open in a [replay](replay.md), its alerts are not checked, and the panel says **Paused during replay** for them (until the replay ends or catches up with real time). When the replay ends, the first new price is compared with the last one before the replay, so a level crossed in the meantime fires then.

## Trend lines

A trend line's level at a moment is read off the line between its two points, in the pair's price steps. Past its points the line has a level only on the sides it is extended to (**Extend left**, **Extend right** in its style). A trend line that is not extended to the right stops having a level after its right point, so its alert can no longer fire there. The level is taken at the moment the update arrives; a spike earlier in the same second or two is compared with that level.

## Channels and horizontal rays

A channel's two edges are the base line and the parallel through its third point, both with the channel's extend flags; the parallel lies a fixed number of price steps from the base. Which one is the upper edge follows from where the third point is. The middle line has no alert. A horizontal ray has a level only from its point on: before that moment its alert cannot fire, as a trend line that is not extended to the left.

## Lines on the log scale

A sloped line (trend line, ray, extended line, channel) is straight on one price scale: the one it was drawn on. A line drawn with **Log** on keeps its level in proportions: halfway between 20 000 and 100 000 it is at 44 721, not 60 000, and one more such stretch to the right it reaches 500 000. Its alert fires where the line is drawn on the log scale. On the linear scale the same line curves, and the alert follows the curve. A log channel keeps its width as a ratio: its edges are the same distance apart on the log scale.

A line drawn on the linear scale (and every line from before 0.8) is linear: on the log scale it bends, and its alert follows the bend. Its style popover has **Straight on: Linear / Log** to change that; the line keeps its points and only the path between them changes. With an active alert the popover shows the level the alert watches now. The first time you open a sloped line that bends on the chart's scale (a linear line on the log scale, or a log line on the linear one), the popover offers to make it straight there; answered once, it does not ask again. A log line cannot be dragged to a price of zero or below: it stops at the last price above zero.

Across a gap in the data (an exchange's maintenance) and on monthly bars a sloped line shows a kink: its level counts time, while the chart counts bars. The alert follows the kink as drawn. The level of a log line is computed by the app's engine; the price shown in the popover and the panel may be one price step off it.

## Sound

A fired alert plays a short two-tone sound in the app, at most once in two seconds: several alerts that fire together sound once. Turn it off in **Settings → Chart → Alerts → Play a sound**, and set its **Volume** there (70 % at first); **Test sound** plays it at that volume. The sound plays while the app is open, also in the background; your system volume applies on top. The operating system's notification stays silent, so Do Not Disturb silences only that. On Linux the sound needs GStreamer's `wavparse` plugin (in `gst-plugins-good`, installed by most desktops); without it the alert still shows its message and notification.

## Only while the app runs

Alerts are checked inside the app. **While Sandchart is closed nothing is checked and nothing fires.** When the app starts again, its alerts start again from the current price; a level crossed while it was closed does not fire. A computer that sleeps checks nothing until it wakes up; then the first new price is compared with the last one before, so a level crossed meanwhile fires then. Keep the app open (it can be in the background) to be alerted.

Alerts an AI agent sets or deletes through the [MCP server](mcp.md) follow the same rule: a running app arms or disarms them within a few seconds; while it is closed they wait for it.

## Limits

- At most **100 alerts active** at once and **500 alerts kept** in all. Delete fired alerts you no longer need.
- At most **30 pairs** with active alerts. Each such pair needs a live connection to the exchange; the pair on the chart shares the chart's connection.
- At most 32 live connections in all, the chart's included. An alert on a new pair is refused when all of them are in use.

An alert that is refused shows the reason in a strip above the chart until you close it (×) or the next change of an alert succeeds.

## Privacy

Alerts stay in the local SQLite file with your drawings. The notification is shown by your own operating system; nothing is sent to a server, there is no account, and the live prices come from the same Binance host as the chart's (see [Privacy and network](../README.md#privacy-and-network)).
