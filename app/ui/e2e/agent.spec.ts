import { expect, test, type Page } from "@playwright/test";
import { pickTool } from "./tools";

const H = 3_600_000;

interface Debug {
  lastBarTime: number | null;
  marks: { drawings: string[]; notes: number; levels: { id: string; y: number }[]; labels: { id: string; x: number; y: number; w: number; h: number }[] };
  noteRowRenders: number;
  agentAxisPrices: number[];
  marksLegend: { left: number; top: number; right: number; bottom: number } | null;
  priceHeight: number;
  plusButton: { x: number; y: number } | null;
  noteMarkers: { x: number; y: number; focused: boolean }[];
  selectedDrawing: string | null;
  plotWidth: number;
  replayHandles: { stop: { x: number; y: number }; take: { x: number; y: number } } | null;
}

type Agent = {
  begin(opts?: { id?: string; symbol?: string; base?: string; back?: number }): string;
  step(n: number): void;
  open(side: "long" | "short", stop: number, take: number): void;
  close(): void;
  end(): void;
  corrupt(): void;
  stale(): void;
  draw(shape: Shape, label?: string): string;
  erase(id: string): void;
  note(text: string): void;
  indicatorOn(module: string, params?: [string, number | boolean | string][]): string;
  indicatorOff(id: string): void;
};

type Anchor = { t: number; p: number };
type Shape =
  | { shape: "level"; p: number }
  | { shape: "trend"; a: Anchor; b: Anchor; extendRight: boolean }
  | { shape: "zone"; a: Anchor; b: Anchor; extendRight: boolean };

/** Calls the mock agent (`window.__sandchartMock.agent`) in the page. */
async function agent<K extends keyof Agent>(page: Page, name: K, ...args: Parameters<Agent[K]>): Promise<ReturnType<Agent[K]>> {
  return page.evaluate(
    ([n, a]) => {
      const m = (window as unknown as { __sandchartMock: { agent: Record<string, (...x: unknown[]) => unknown> } }).__sandchartMock.agent;
      return m[n as string]!(...(a as unknown[]));
    },
    [name, args] as const,
  ) as Promise<ReturnType<Agent[K]>>;
}

async function openChart(page: Page): Promise<void> {
  await page.goto("/?mockLatency=5");
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
}

const lastBar = (page: Page) =>
  page.evaluate(() => (window as unknown as { __sandchartDebug: Debug }).__sandchartDebug.lastBarTime!);
const stat = (page: Page, id: string) => page.getByTestId(`replay-stat-${id}`);
const savedFile = (page: Page) =>
  page.evaluate(() => (window as unknown as { __sandchartMock: { replayFile(): string | null } }).__sandchartMock.replayFile());

/** Waits until the mock answered `n` `agentSessions` calls in all, and the page drew the answer. */
async function readsDone(page: Page, n: number): Promise<void> {
  await expect
    .poll(() => page.evaluate(() => (window as unknown as { __sandchartMock: { agentSessionReads: number } }).__sandchartMock.agentSessionReads))
    .toBe(n);
  await page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));
}

/** The mock's call counters (`window.__sandchartMock`). */
const counter = (page: Page, name: "replayReads" | "replayWrites") =>
  page.evaluate((n) => (window as unknown as { __sandchartMock: Record<string, number> }).__sandchartMock[n]!, name);

/** Two animation frames: anything a key or an event set off has reached the backend and the screen. */
const frames = (page: Page) => page.evaluate(() => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))));

/** Presses Replay and waits for picking, where the bar offers to watch an agent. */
async function pick(page: Page): Promise<void> {
  await page.getByTestId("replay-button").click();
  await expect(page.getByTestId("replay-hint")).toBeVisible();
}

/** Begins a mock agent session 300 bars back, follows it, and resolves to its first revealed bar. */
async function watch(page: Page): Promise<number> {
  await agent(page, "begin");
  await pick(page);
  await page.getByTestId("replay-watch").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "on");
  await expect(page.getByTestId("replay-agent")).toHaveText("Agent · BTCUSDT 1h");
  // The last revealed bar is the one that closes at the agent's cut.
  const cut = Number(await page.getByTestId("replay-time").getAttribute("data-time"));
  await expect.poll(() => lastBar(page)).toBe(cut - H);
  return cut - H;
}

test("the Watch button appears only with an active session", async ({ page }) => {
  await openChart(page);
  await pick(page);
  await readsDone(page, 1);
  await expect(page.getByTestId("replay-watch")).toHaveCount(0);
  await page.getByTestId("replay-cancel").click();

  await agent(page, "begin");
  await pick(page);
  await expect(page.getByTestId("replay-watch")).toBeVisible();
  await expect(page.getByTestId("replay-watch")).toHaveText("Watch agent");
  // At the end of the group, after Open.
  const open = (await page.getByTestId("replay-open").boundingBox())!;
  const watchBox = (await page.getByTestId("replay-watch").boundingBox())!;
  expect(watchBox.x).toBeGreaterThanOrEqual(open.x + open.width);
  await page.getByTestId("replay-cancel").click();

  // An ended session is not offered.
  await agent(page, "end");
  await pick(page);
  await readsDone(page, 3);
  await expect(page.getByTestId("replay-watch")).toHaveCount(0);
});

test("the Watch button stays inside a narrow bar and overlaps nothing", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 700 });
  await openChart(page);
  await agent(page, "begin");
  await pick(page);
  const watch = page.getByTestId("replay-watch");
  await expect(watch).toBeVisible();
  const bar = (await page.getByTestId("replay-bar").boundingBox())!;
  const w = (await watch.boundingBox())!;
  const open = (await page.getByTestId("replay-open").boundingBox())!;
  const cancel = (await page.getByTestId("replay-cancel").boundingBox())!;
  expect(w.x).toBeGreaterThanOrEqual(bar.x);
  expect(w.x + w.width).toBeLessThanOrEqual(bar.x + bar.width);
  expect(w.x).toBeGreaterThanOrEqual(open.x + open.width);
  expect(w.x + w.width).toBeLessThanOrEqual(cancel.x);
});

test("several active sessions open a list by pair, base and last update", async ({ page }) => {
  await openChart(page);
  await agent(page, "begin", { id: "btc" });
  await agent(page, "begin", { id: "eth", symbol: "ETHUSDT", base: "4h", back: 100 });
  await pick(page);
  await page.getByTestId("replay-watch").click();
  const list = page.getByTestId("replay-agents-menu");
  await expect(list.getByRole("menuitem")).toHaveText([/^ETHUSDT 4h · /, /^BTCUSDT 1h · /]);
  await list.getByRole("menuitem").first().click();
  await expect(page.getByTestId("replay-agent")).toHaveText("Agent · ETHUSDT 4h");
  await expect(page.getByTestId("symbol-button")).toContainText("ETHUSDT");
});

test("following shows the agent's bars and trades, read-only", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  // No trade, step or play controls while following.
  for (const id of ["replay-step", "replay-play", "replay-buy", "replay-sell", "replay-close", "replay-interval", "replay-select", "replay-exit"]) {
    await expect(page.getByTestId(id)).toHaveCount(0);
  }
  // A follow starts at 5 bars a second, so a long step plays instead of jumping.
  await expect(page.getByTestId("replay-follow-speed")).toHaveText("5x");
  await page.getByTestId("replay-follow-speed").click();
  await expect(
    page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "5x" }),
  ).toBeChecked();
  await page.keyboard.press("Escape");

  await agent(page, "step", 5);
  await expect.poll(() => lastBar(page)).toBe(first + 5 * H);

  // The trade keys do nothing.
  await page.mouse.move(10, 10);
  for (const k of ["Shift+B", "Shift+S", "Shift+C"]) await page.keyboard.press(k);
  await frames(page);
  expect(await counter(page, "replayWrites")).toBe(0);
  expect(await lastBar(page)).toBe(first + 5 * H);
  await expect(stat(page, "open-r")).toHaveText("—");

  // The agent's long is drawn, without handles to drag.
  // Levels far from any mock price, so neither is hit.
  await agent(page, "open", "long", 1, 2 ** 52);
  await expect(stat(page, "open-r")).not.toHaveText("—");
  await frames(page);
  expect(await page.evaluate(() => (window as unknown as { __sandchartDebug: Debug }).__sandchartDebug.replayHandles)).toBeNull();

  // Its exit puts one trade in the results.
  await agent(page, "step", 2);
  await agent(page, "close");
  await expect(stat(page, "trades")).toHaveText("1");
  await expect(stat(page, "open-r")).toHaveText("—");
  await expect(page.getByTestId("replay-trade")).toHaveCount(1);
});

test("the speed picker paces the agent's bars; Live jumps to the newest", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  const menu = page.getByTestId("replay-follow-speed-menu");
  await expect(menu.getByRole("menuitemradio")).toHaveText(["1x", "2x", "5x", "10x", "Live"]);
  await menu.getByRole("menuitemradio", { name: "2x" }).click();
  await expect(page.getByTestId("replay-follow-speed")).toHaveText("2x");
  await agent(page, "step", 6);
  // Two bars a second: not all six at once.
  await expect.poll(() => lastBar(page)).toBeGreaterThan(first);
  expect(await lastBar(page)).toBeLessThan(first + 6 * H);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await expect.poll(() => lastBar(page)).toBe(first + 6 * H);
});

test("disconnect leaves the agent's session in review, never tradeable; save matches the panel", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await agent(page, "step", 3);
  await agent(page, "open", "long", 1, 2 ** 52);
  await agent(page, "step", 2);
  await agent(page, "close");
  await expect(stat(page, "trades")).toHaveText("1");
  const ids = ["trades", "win-rate", "total-r", "average-r", "profit-factor", "max-drawdown", "losing-streak"];
  const panel = await Promise.all(ids.map((id) => stat(page, id).textContent()));

  // Save while following: the agent's session as it is shown.
  await page.getByTestId("replay-save").click();
  await expect.poll(() => savedFile(page)).not.toBeNull();
  const text = (await savedFile(page))!;

  await page.getByTestId("replay-disconnect").click();
  // A review of the agent's session at its last bar: no Buy, Sell or Step ever; Save and Exit stay.
  await expect(page.getByTestId("replay-agent")).toHaveText("Review · BTCUSDT 1h");
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "true");
  for (const id of ["replay-buy", "replay-sell", "replay-step", "replay-close", "review-close", "replay-disconnect"]) {
    await expect(page.getByTestId(id)).toHaveCount(0);
  }
  await expect(page.getByTestId("replay-exit")).toBeVisible();
  await expect(page.getByTestId("replay-save")).toBeVisible();
  expect(await lastBar(page)).toBe(first + 5 * H);
  // The agent's next bars no longer arrive: nothing even asks for them.
  const reads = await counter(page, "replayReads");
  await agent(page, "step", 4);
  await frames(page);
  expect(await counter(page, "replayReads")).toBe(reads);
  expect(await lastBar(page)).toBe(first + 5 * H);

  // The file opens to the same results as the panel showed.
  // Saved as it is: the exit asks nothing.
  await page.getByTestId("replay-exit").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "off");
  await pick(page);
  await page.getByTestId("replay-file").setInputFiles({ name: "agent.replay", mimeType: "application/json", buffer: Buffer.from(text) });
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "on");
  await expect.poll(() => lastBar(page)).toBe(first + 5 * H);
  expect(await Promise.all(ids.map((id) => stat(page, id).textContent()))).toEqual(panel);
});

test("a broken agent row shows the error and keeps the chart; ended and stale say so", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await agent(page, "step", 2);
  await expect.poll(() => lastBar(page)).toBe(first + 2 * H);
  const reads = await counter(page, "replayReads");
  await agent(page, "corrupt");
  const banner = page.getByTestId("agent-status");
  await expect(banner).toHaveText(
    "Cannot show the agent's session: this app's candles differ from the agent's. Disconnect and watch again.",
  );
  await expect(banner).toHaveAttribute("data-tone", "warning");
  // The chart stays: the failure asks for nothing.
  await frames(page);
  expect(await counter(page, "replayReads")).toBe(reads);
  expect(await lastBar(page)).toBe(first + 2 * H);
  // The next good row clears it.
  await agent(page, "step", 1);
  await expect(banner).toHaveCount(0);
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);

  await agent(page, "stale");
  await expect(banner).toHaveText("No update from the agent for a minute");
  await agent(page, "step", 1);
  await expect(banner).toHaveCount(0);

  await agent(page, "end");
  await expect(banner).toHaveText("The agent finished the session");
  // News, not trouble; the bar says no "End of data"; nothing is left for the speed picker.
  await expect(banner).toHaveAttribute("data-tone", "info");
  await expect(page.getByTestId("replay-bar")).not.toContainText("End of data");
  await expect(page.getByTestId("replay-follow-speed")).toBeDisabled();
  // The controls stay.
  await expect(page.getByTestId("replay-disconnect")).toBeVisible();
  await expect(page.getByTestId("replay-save")).toBeVisible();
});

test("a timeframe below the agent's base is refused in the app's words and keeps the chart's", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  const tfButton = (tf: string) => page.locator(".timeframes").getByRole("button", { name: tf, exact: true });
  // 4h builds from the agent's 1h: it shows at once, and the agent's bars keep coming.
  await tfButton("4h").click();
  await expect.poll(() => lastBar(page)).toBe(first - (first % (4 * H)));
  await expect(page.getByTestId("replay-agent")).toHaveText("Agent · BTCUSDT 1h");
  // 15m would re-base the agent's session: the app says so itself, the engine is not asked.
  await tfButton("15m").click();
  const notice = page.getByTestId("agent-notice");
  await expect(notice).toHaveText("The agent steps 1h bars; lower timeframes are not available while watching");
  expect(await counter(page, "replayWrites")).toBe(0);
  await expect(tfButton("4h")).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "on");
  await expect(page.getByTestId("replay-error")).toHaveCount(0);
  // The agent's next event replaces it: one banner at a time.
  await agent(page, "stale");
  await expect(notice).toHaveCount(0);
  await expect(page.getByTestId("agent-status")).toHaveText("No update from the agent for a minute");
});

test("a pair switch or the Replay button asks before it stops watching", async ({ page }) => {
  await openChart(page);
  await watch(page);
  const confirm = page.getByTestId("agent-stop-confirm");
  await page.locator('[data-testid="watchlist-row"][data-symbol="ETHUSDT"]').click();
  await expect(confirm).toContainText("Stop watching the agent's session?");
  await confirm.getByTestId("agent-stop-confirm-cancel").click();
  await expect(confirm).toHaveCount(0);
  await expect(page.getByTestId("replay-agent")).toBeVisible();
  await expect(page.getByTestId("symbol-button")).toContainText("BTCUSDT");

  await page.getByTestId("replay-button").click();
  await expect(confirm).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(confirm).toHaveCount(0);
  await expect(page.getByTestId("replay-agent")).toBeVisible();

  await page.locator('[data-testid="watchlist-row"][data-symbol="ETHUSDT"]').click();
  await expect(confirm.getByTestId("agent-stop-confirm-ok")).toHaveText("Stop watching");
  await confirm.getByTestId("agent-stop-confirm-ok").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "off");
  await expect(page.getByTestId("symbol-button")).toContainText("ETHUSDT");

  await page.locator('[data-testid="watchlist-row"][data-symbol="BTCUSDT"]').click();
  await expect(page.getByTestId("symbol-button")).toContainText("BTCUSDT");
  // The same agent session, watched again.
  await pick(page);
  await page.getByTestId("replay-watch").click();
  await expect(page.getByTestId("replay-agent")).toBeVisible();
  await page.getByTestId("replay-button").click();
  await page.getByTestId("agent-stop-confirm-ok").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "off");
});

test("the lag behind the agent shows when not Live", async ({ page }) => {
  await openChart(page);
  await watch(page);
  const behind = page.getByTestId("replay-behind");
  // Caught up with an agent still at work: it says so where the lag goes.
  await expect(behind).toHaveText("waiting for the agent");
  const speed = page.getByTestId("replay-follow-speed");
  const width = (await speed.boundingBox())!.width;
  await speed.click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "1x" }).click();
  await expect(speed).toHaveText("1x");
  // The speed control keeps its width whatever it says.
  expect((await speed.boundingBox())!.width).toBe(width);
  await agent(page, "step", 30);
  await expect(behind).toHaveText(/^−(2\d) bars$/);
  await speed.click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await expect(behind).toHaveText("waiting for the agent");
  await expect(behind).toHaveAttribute("data-behind", "0");
  await agent(page, "end");
  await expect(behind).toHaveText("");
});

test("the session list tells sessions on one pair apart by their replay time", async ({ page }) => {
  await openChart(page);
  await agent(page, "begin", { id: "a", back: 300 });
  await agent(page, "begin", { id: "b", back: 100 });
  await agent(page, "begin", { id: "c", symbol: "ETHUSDT", base: "4h", back: 50 });
  await pick(page);
  await page.getByTestId("replay-watch").click();
  const rows = page.getByTestId("replay-agents-menu").getByRole("menuitem");
  await expect(rows).toHaveCount(3);
  const texts = await rows.allTextContents();
  expect(texts[1]).toMatch(/^BTCUSDT 1h · \d{1,2} \w{3} \d{4} \d{2}:\d{2} · /);
  expect(texts[1]!.split(" · ")[1]).not.toBe(texts[2]!.split(" · ")[1]);
});

test("a session started after Replay was pressed is offered within seconds", async ({ page }) => {
  await page.clock.install();
  await openChart(page);
  await pick(page);
  await readsDone(page, 1);
  await expect(page.getByTestId("replay-watch")).toHaveCount(0);
  await agent(page, "begin");
  await page.clock.runFor(5_000);
  await expect(page.getByTestId("replay-watch")).toBeVisible();
});

for (const lang of ["en", "ru"] as const) {
  test(`both replay bars fit a 1000×700 window (${lang})`, async ({ page }) => {
    await page.setViewportSize({ width: 1000, height: 700 });
    await page.addInitScript((l) => localStorage.setItem("sandchart.lang", l), lang);
    await openChart(page);
    await agent(page, "begin");
    await pick(page);
    await page.getByTestId("replay-watch").click();
    await expect(page.getByTestId("replay-agent")).toBeVisible();
    // With the agent's marks on: a level, a note line under the chart, its indicator, "waiting".
    await agent(page, "draw", { shape: "level", p: await closeTicks(page) }, "support");
    await agent(page, "indicatorOn", "builtin.bollinger");
    await agent(page, "note", "a long line of reasoning that will not fit the width of a narrow window at all, so it is cut");
    await expect(page.getByTestId("replay-note")).toBeVisible();
    await expect(page.getByTestId("replay-behind")).toHaveAttribute("data-waiting", "true");
    await fits(page);
    await page.getByTestId("replay-save").click();
    await expect.poll(() => savedFile(page)).not.toBeNull();
    const text = (await savedFile(page))!;
    // The review bar Disconnect leaves.
    await page.getByTestId("replay-disconnect").click();
    await expect(page.getByTestId("watch-back")).toBeVisible();
    await fits(page);
    // The manual bar of the saved file, then its review.
    await page.getByTestId("replay-exit").click();
    await pick(page);
    await page.getByTestId("replay-file").setInputFiles({ name: "agent.replay", mimeType: "application/json", buffer: Buffer.from(text) });
    await expect(page.getByTestId("replay-step")).toBeVisible();
    await fits(page);
    // No room for its name here: the review button is its icon.
    await expect(page.getByTestId("replay-review").locator(".replay-review-label")).toBeHidden();
    await page.getByTestId("replay-review").click();
    await expect(page.getByTestId("review-close")).toBeVisible();
    await fits(page);
  });

  test(`a wide window names Review from start in full (${lang})`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 800 });
    await page.addInitScript((l) => localStorage.setItem("sandchart.lang", l), lang);
    await openChart(page);
    await agent(page, "begin");
    await pick(page);
    await page.getByTestId("replay-watch").click();
    await expect(page.getByTestId("replay-agent")).toBeVisible();
    await agent(page, "step", 2);
    await page.getByTestId("replay-save").click();
    await expect.poll(() => savedFile(page)).not.toBeNull();
    const text = (await savedFile(page))!;
    await page.getByTestId("replay-disconnect").click();
    await page.getByTestId("replay-exit").click();
    await pick(page);
    await page.getByTestId("replay-file").setInputFiles({ name: "agent.replay", mimeType: "application/json", buffer: Buffer.from(text) });
    await expect(page.getByTestId("replay-step")).toBeVisible();
    const label = page.getByTestId("replay-review").locator(".replay-review-label");
    // Beside the watchlist the manual bar's own labels take the room: its icon only.
    await expect(label).toBeHidden();
    await fits(page);
    await page.getByTestId("watchlist-hide").click();
    await expect(label).toBeVisible();
    await expect(label).toHaveText(lang === "en" ? "Review from start" : /\S/);
    // Whole, not cut: the button is as wide as its icon and name.
    const clip = await page.getByTestId("replay-review").evaluate((b) => ({ scroll: b.scrollWidth, client: b.clientWidth }));
    expect(clip.scroll).toBeLessThanOrEqual(clip.client);
    await fits(page);
  });
}

/** The close of the last shown bar in ticks (scale 2), read from the legend. */
async function closeTicks(page: Page): Promise<number> {
  await page.mouse.move(5, 5);
  const text = (await page.getByTestId("legend").textContent())!;
  return Math.round(Number(/(?:C|Закр)\s*([\d.]+)/.exec(text)![1]) * 100);
}

const dbg = (page: Page) => page.evaluate(() => ({ ...(window as unknown as { __sandchartDebug: Debug }).__sandchartDebug }));
const drawingWrites = (page: Page) =>
  page.evaluate(() => (window as unknown as { __sandchartMock: { drawingWrites: number } }).__sandchartMock.drawingWrites);

test("the agent's level, trend and zone appear on the chart and vanish when it erases them", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 10);
  await expect.poll(() => lastBar(page)).toBe(first + 10 * H);
  const p = await closeTicks(page);
  const level = await agent(page, "draw", { shape: "level", p }, "support");
  const trend = await agent(page, "draw", { shape: "trend", a: { t: first, p: p - 200 }, b: { t: first + 8 * H, p }, extendRight: true }, "trend");
  const zone = await agent(page, "draw", { shape: "zone", a: { t: first + 2 * H, p: p - 100 }, b: { t: first + 6 * H, p: p + 100 }, extendRight: false });
  expect([level, trend, zone]).toEqual(["d1", "d2", "d3"]);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1", "d2", "d3"]);

  // Not the user's drawings: on the level itself, nothing selects, deletes, undoes, drags or alerts.
  const box = (await page.getByTestId("chart").boundingBox())!;
  const { plotWidth, marks } = await dbg(page);
  // Right of the bar it was drawn at: a level is a ray from there.
  const lx = box.x + plotWidth - 140;
  const ly = box.y + marks.levels.find((l) => l.id === level)!.y;
  await page.mouse.click(lx, ly);
  await frames(page);
  expect((await dbg(page)).selectedDrawing).toBeNull();
  // (Not Backspace: with nothing selected, WebKit takes it as "back" and leaves the page.)
  for (const k of ["Delete", "Meta+KeyZ", "Control+KeyZ", "Alt+KeyA"]) await page.keyboard.press(k);
  await page.mouse.move(lx, ly);
  await page.mouse.down();
  await page.mouse.move(lx, ly + 60, { steps: 6 });
  await page.mouse.up();
  await page.mouse.click(lx, ly, { button: "right" });
  await frames(page);
  await expect(page.getByTestId("drawing-menu")).toHaveCount(0);
  await page.keyboard.press("Escape");
  // Hovering it only says what it is: the agent's, read-only; the cursor stays the plain one.
  await page.mouse.move(lx + 40, box.y + (await dbg(page)).marks.levels.find((l) => l.id === level)!.y);
  await expect(page.getByTestId("marks-tip")).toHaveText("Agent's drawing · read-only · support");
  expect(await page.locator('[data-testid="chart"] canvas').last().evaluate((el) => getComputedStyle(el).cursor)).not.toMatch(/pointer|move|grab/);
  expect((await dbg(page)).selectedDrawing).toBeNull();
  // The "+" at the level's price offers only the user's own line, never an alert on the agent's.
  const y = box.y + (await dbg(page)).marks.levels.find((l) => l.id === level)!.y;
  await page.mouse.move(lx, y);
  await frames(page);
  const plus = (await dbg(page)).plusButton!;
  await page.mouse.move(box.x + plus.x, box.y + plus.y);
  await frames(page);
  await page.mouse.click(box.x + plus.x, box.y + plus.y);
  await expect(page.getByTestId("price-menu")).toBeVisible();
  await expect(page.getByTestId("price-menu-alert")).toHaveCount(0);
  await page.keyboard.press("Escape");
  expect((await dbg(page)).selectedDrawing).toBeNull();
  expect(await drawingWrites(page)).toBe(0);
  expect(await page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.alerts") ?? "[]") as unknown[])).toEqual([]);
  expect((await dbg(page)).marks.drawings).toEqual(["d1", "d2", "d3"]);

  // The user's own level, drawn with the agent's on screen, still selects and deletes.
  await pickTool(page, "lines", "hline");
  await page.mouse.click(lx, box.y + 60);
  await expect.poll(async () => (await dbg(page)).selectedDrawing).not.toBeNull();
  expect(await drawingWrites(page)).toBe(1);
  await page.keyboard.press("Delete");
  await expect.poll(async () => (await dbg(page)).selectedDrawing).toBeNull();
  expect(await drawingWrites(page)).toBe(2);
  expect((await dbg(page)).marks.drawings).toEqual(["d1", "d2", "d3"]);

  await agent(page, "erase", trend);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1", "d3"]);
  await agent(page, "erase", level);
  await agent(page, "erase", zone);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);
});

test("the notes list mounts at most 200 rows and draws none again when only the bars move", async ({ page }) => {
  await openChart(page);
  await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await page.evaluate(() => {
    const a = (window as unknown as { __sandchartMock: { agent: { note(t: string): void } } }).__sandchartMock.agent;
    for (let i = 1; i <= 2000; i++) a.note(`note ${i}`);
  });
  await expect(page.getByTestId("replay-tab-notes")).toContainText("2000");
  await page.getByTestId("replay-tab-notes").click();
  const rows = page.getByTestId("replay-note-row");
  await expect(rows).toHaveCount(200);
  // A journal: the newest at the bottom, the older ones behind a row at the top.
  await expect(rows.first()).toContainText("note 1801");
  await expect(rows.last()).toContainText("note 2000");
  await expect(page.getByTestId("replay-notes-older")).toHaveText("1800 older notes");
  const renders = (await dbg(page)).noteRowRenders;
  // New bars, no new marks: the controller changes several times, the rows stay as they are.
  const before = await lastBar(page);
  await agent(page, "step", 3);
  await expect.poll(() => lastBar(page)).toBe(before + 3 * H);
  await frames(page);
  expect((await dbg(page)).noteRowRenders).toBe(renders);
  await page.getByTestId("replay-notes-older").click();
  await expect(rows).toHaveCount(400);
});

test("an agent's indicator that cannot be computed keeps its legend row with the error", async ({ page }) => {
  await page.goto("/?mockLatency=5&mockIndicatorError=1");
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
  await watch(page);
  await agent(page, "indicatorOn", "builtin.bollinger");
  const row = page.locator('[data-testid="indicator-legend-row"][data-agent="true"]');
  await expect(row).toHaveAttribute("data-error", "true");
  await expect(row.getByTestId("indicator-error")).toContainText("mock: out of fuel");
  await expect(row.getByTestId("indicator-agent")).toHaveText("Agent");
});

test("in a paced follow a note shows only when its bar is reached, and that bar holds about 2 s", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "1x" }).click();
  await expect(page.getByTestId("replay-follow-speed")).toHaveText("1x");
  await agent(page, "step", 2);
  await agent(page, "note", "waiting for a retest of the level");
  await agent(page, "step", 3);
  const line = page.getByTestId("replay-note");
  // The first bar shows at once; the note's (second) bar a second later.
  await expect.poll(() => lastBar(page)).toBe(first + H);
  expect(await line.count()).toBe(0);
  expect((await dbg(page)).marks.notes).toBe(0);
  await expect(line).toBeVisible();
  const shownAt = Date.now();
  expect(await lastBar(page)).toBe(first + 2 * H);
  await expect(line).toContainText("waiting for a retest of the level");
  await expect(line).toHaveAttribute("title", "waiting for a retest of the level");
  expect((await dbg(page)).marks.notes).toBe(1);
  // The next bar comes after the 2 s hold, not after the 1 s beat.
  await expect.poll(() => lastBar(page), { timeout: 5_000 }).toBe(first + 3 * H);
  expect(Date.now() - shownAt).toBeGreaterThan(1_500);
});

test("the agent's Bollinger shows in the legend with its tag and goes when the replay closes", async ({ page }) => {
  await openChart(page);
  await watch(page);
  await agent(page, "indicatorOn", "builtin.bollinger", [["period", 20], ["mult", 2]]);
  const row = page.locator('[data-testid="indicator-legend-row"][data-agent="true"]');
  await expect(row).toHaveCount(1);
  await expect(row.getByTestId("indicator-title")).toHaveText(/^Bollinger Bands 20 2/);
  await expect(row.getByTestId("indicator-agent")).toHaveText("Agent");
  await expect(row.locator("button")).toHaveCount(0);
  await expect(row.getByTestId("indicator-value").first()).not.toHaveText("—");
  await page.getByTestId("replay-disconnect").click();
  await expect(page.getByTestId("replay-agent")).toHaveText("Review · BTCUSDT 1h");
  await expect(row).toHaveCount(1);
  await page.getByTestId("replay-exit").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "off");
  await expect(row).toHaveCount(0);
});

test("a note in the results list puts its bar in the middle of the chart", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "note", "the first note");
  await agent(page, "step", 40);
  await agent(page, "note", "the second note");
  await expect.poll(() => lastBar(page)).toBe(first + 40 * H);
  await page.getByTestId("replay-tab-notes").click();
  const rows = page.getByTestId("replay-note-row");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("the first note");
  await expect(page.getByTestId("replay-tab-notes")).toContainText("2");
  // Pan far into the past, so neither marker is in view.
  const box = (await page.getByTestId("chart").boundingBox())!;
  await page.mouse.move(box.x + 300, box.y + 200);
  await page.mouse.down();
  await page.mouse.move(box.x + 300 + 900, box.y + 200, { steps: 10 });
  await page.mouse.up();
  await expect.poll(async () => (await dbg(page)).noteMarkers.length).toBe(0);
  await rows.first().click();
  await expect.poll(async () => (await dbg(page)).noteMarkers.length).toBeGreaterThan(0);
  const { noteMarkers, plotWidth } = await dbg(page);
  expect(Math.abs(noteMarkers[0]!.x - plotWidth / 2)).toBeLessThan(20);
  // The picked note: its row is selected and its marker highlighted, until another is picked.
  await expect(rows.first()).toHaveAttribute("aria-selected", "true");
  expect(noteMarkers[0]!.focused).toBe(true);
  // A pick while watching is a seek: the chart shows that moment, the later note is not there
  // yet, and a strip says how far the agent is ahead.
  await expect.poll(() => lastBar(page)).toBe(first);
  await expect(rows).toHaveCount(1);
  await expect(page.getByTestId("replay-past")).toContainText("the agent is 40 bars ahead");
  await page.getByTestId("replay-past-newest").click();
  await expect.poll(() => lastBar(page)).toBe(first + 40 * H);
  await expect(page.getByTestId("replay-past")).toHaveAttribute("data-behind", "0");
  await expect(page.getByTestId("replay-past")).toContainText("the agent's newest bar");
  await expect(page.getByTestId("replay-past-newest")).toBeHidden();
  await expect(rows).toHaveCount(2);
  await rows.last().click();
  await expect(rows.last()).toHaveAttribute("aria-selected", "true");
  await expect(rows).toHaveCount(2);
});

test("a long note reads in full in the list and on the marker, and in three lines under the chart", async ({ page }) => {
  await openChart(page);
  await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  const long = `${"The higher timeframe is still ranging and the level held twice; ".repeat(7)}END`;
  await agent(page, "note", "an earlier note on the same bar");
  await agent(page, "note", long);
  const line = page.getByTestId("replay-note");
  await expect(line).toHaveAttribute("title", long);
  // Three lines at most, whatever the length.
  const h = (await line.locator(".replay-note-clamp").boundingBox())!.height;
  expect(h).toBeLessThanOrEqual(3 * 16 + 1);
  expect(h).toBeGreaterThan(2 * 16);
  // The list holds the whole text.
  await page.getByTestId("replay-tab-notes").click();
  const cell = page.getByTestId("replay-note-row").last().locator(".replay-note-cell");
  await expect(cell).toHaveText(long);
  const cellBox = (await cell.boundingBox())!;
  expect(cellBox.height).toBeGreaterThan(40);
  // The marker's tooltip lists both notes of the bar, oldest first, with their whole text (read
  // after the list took its room from the chart).
  await frames(page);
  await frames(page);
  const box = (await page.getByTestId("chart").boundingBox())!;
  const mk = (await dbg(page)).noteMarkers.at(-1)!;
  await page.mouse.move(box.x + mk.x, box.y + mk.y);
  const tip = page.getByTestId("marks-tip");
  await expect(tip).toHaveAttribute("data-kind", "notes");
  await expect(tip.getByTestId("marks-tip-note")).toHaveCount(2);
  await expect(tip.getByTestId("marks-tip-note").first()).toContainText("an earlier note on the same bar");
  await expect(tip.getByTestId("marks-tip-note").last()).toContainText("END");
  expect((await tip.boundingBox())!.width).toBeLessThanOrEqual(362);
});

test("a level starts at the bar the agent drew it at, and its price shows on the axis", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 10);
  await expect.poll(() => lastBar(page)).toBe(first + 10 * H);
  const p = await closeTicks(page);
  await agent(page, "draw", { shape: "level", p }, "support");
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
  const box = (await page.getByTestId("chart").boundingBox())!;
  const y = (await dbg(page)).marks.levels[0]!.y;
  const { plotWidth } = await dbg(page);
  // Left of its bar there is no line to hover; on it, the read-only hint.
  await page.mouse.move(box.x + 20, box.y + y);
  await frames(page);
  await expect(page.getByTestId("marks-tip")).toHaveCount(0);
  await page.mouse.move(box.x + plotWidth - 120, box.y + y);
  await expect(page.getByTestId("marks-tip")).toHaveText("Agent's drawing · read-only · support");
  // Its price is tagged on the price axis.
  expect((await dbg(page)).agentAxisPrices).toEqual([p]);
});

test("the notes list follows new notes at its end and stays put when scrolled back", async ({ page }) => {
  await openChart(page);
  await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  const many = (from: number, to: number) =>
    page.evaluate(
      ([a, b]) => {
        const ag = (window as unknown as { __sandchartMock: { agent: { note(t: string): void } } }).__sandchartMock.agent;
        for (let i = a!; i <= b!; i++) ag.note(`note ${i}`);
      },
      [from, to],
    );
  await many(1, 30);
  await page.getByTestId("replay-tab-notes").click();
  const list = page.getByTestId("replay-notes");
  const atEnd = () => list.evaluate((el) => el.scrollTop + el.clientHeight >= el.scrollHeight - 4);
  await expect.poll(atEnd).toBe(true);
  await many(31, 32);
  await expect(page.getByTestId("replay-note-row").last()).toContainText("note 32");
  await expect.poll(atEnd).toBe(true);
  await expect(page.getByTestId("replay-notes-new")).toHaveCount(0);
  // Scrolled back: it stays, and a row offers the new notes.
  await list.evaluate((el) => (el.scrollTop = 0));
  await list.dispatchEvent("scroll");
  await many(33, 33);
  await expect(page.getByTestId("replay-notes-new")).toHaveText("New notes ↓");
  expect(await list.evaluate((el) => el.scrollTop)).toBe(0);
  await page.getByTestId("replay-notes-new").click();
  await expect.poll(atEnd).toBe(true);
  await expect(page.getByTestId("replay-notes-new")).toHaveCount(0);
});

test("Hide all drawings hides the agent's too, but not its notes", async ({ page }) => {
  await openChart(page);
  await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "draw", { shape: "level", p: await closeTicks(page) }, "support");
  await agent(page, "note", "still here");
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
  await page.getByTestId("tool-hide-all").click();
  await page.getByTestId("visibility-menu-toggle").click();
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);
  expect((await dbg(page)).marks.notes).toBe(1);
  await expect(page.getByTestId("replay-note")).toBeVisible();
  await page.getByTestId("tool-hide-all").click();
  await page.getByTestId("visibility-menu-toggle").click();
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
});

test("label pills keep clear of the legend with an indicator in its own pane", async ({ page }) => {
  await page.goto("/?mockLatency=5&mockIndicators=rsi");
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 4);
  await expect.poll(() => lastBar(page)).toBe(first + 4 * H);
  // A zone whose top-left label would sit in the legend: it moves below the legend's box.
  const p = await closeTicks(page);
  await agent(page, "draw", { shape: "zone", a: { t: first - 60 * H, p: p * 2 }, b: { t: first - 50 * H, p: p - 20_000 }, extendRight: false }, "demand");
  await expect.poll(async () => (await dbg(page)).marks.labels.length).toBe(1);
  const legend = (await page.getByTestId("legend").boundingBox())!;
  const chart = (await page.getByTestId("chart").boundingBox())!;
  const label = (await dbg(page)).marks.labels[0]!;
  expect(chart.y + label.y).toBeGreaterThanOrEqual(legend.y + legend.height);
  // The own pane's legend is not part of it: the price plot's legend stays at the top.
  expect((await dbg(page)).marksLegend!.bottom).toBeLessThan((await dbg(page)).priceHeight);
});

test("a saved file with marks opens with them", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 5);
  await expect.poll(() => lastBar(page)).toBe(first + 5 * H);
  await agent(page, "draw", { shape: "level", p: await closeTicks(page) }, "support");
  await agent(page, "indicatorOn", "builtin.ema");
  await agent(page, "note", "saved with the file");
  await expect(page.getByTestId("replay-note")).toBeVisible();
  await page.getByTestId("replay-save").click();
  await expect.poll(() => savedFile(page)).not.toBeNull();
  const text = (await savedFile(page))!;
  expect(text).toContain('"version": 3');
  await page.getByTestId("replay-disconnect").click();
  await page.getByTestId("replay-exit").click();
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "off");
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);

  await pick(page);
  await page.getByTestId("replay-file").setInputFiles({ name: "agent.replay", mimeType: "application/json", buffer: Buffer.from(text) });
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "on");
  // An ordinary replay bar, the marks read-only.
  await expect(page.getByTestId("replay-step")).toBeVisible();
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
  await expect(page.getByTestId("replay-note")).toContainText("saved with the file");
  await expect(page.locator('[data-testid="indicator-legend-row"][data-agent="true"]')).toHaveCount(1);
  expect(await drawingWrites(page)).toBe(0);
});

/** Every control of the replay bar is inside the bar and clear of the watchlist, once the layout has settled. */
async function fits(page: Page): Promise<void> {
  await expect(async () => fitsNow(page)).toPass({ timeout: 3_000 });
}

async function fitsNow(page: Page): Promise<void> {
  const bar = (await page.getByTestId("replay-bar").boundingBox())!;
  // No side column once the watchlist is hidden.
  const side = (await page.locator(".side").count()) ? await page.locator(".side").boundingBox() : null;
  const boxes = await page.getByTestId("replay-bar").locator("button, .replay-time, .replay-agent, .replay-behind").evaluateAll((els) =>
    els.map((e) => {
      const r = e.getBoundingClientRect();
      return { id: e.getAttribute("data-testid") ?? e.className, left: r.left, right: r.right, width: r.width };
    }),
  );
  expect(boxes.length).toBeGreaterThan(4);
  for (const b of boxes) {
    expect(b.width, b.id).toBeGreaterThan(0);
    expect(b.left, b.id).toBeGreaterThanOrEqual(bar.x);
    expect(b.right, b.id).toBeLessThanOrEqual(bar.x + bar.width);
    if (side) expect(b.right, b.id).toBeLessThanOrEqual(side.x);
  }
  // The note line under the chart stays in the chart's column too.
  const note = (await page.getByTestId("replay-note").count()) ? await page.getByTestId("replay-note").boundingBox() : null;
  if (note && side) expect(note.x + note.width).toBeLessThanOrEqual(side.x);
}

test("pause holds the shown bar while the agent goes on, and the lag grows", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await page.getByTestId("watch-play").click();
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "true");
  await expect(page.getByTestId("replay-behind")).toHaveText("paused");
  await agent(page, "step", 6);
  await expect(page.getByTestId("replay-behind")).toHaveText("paused −6 bars");
  expect(await lastBar(page)).toBe(first);
  await expect(page.getByTestId("replay-past")).toContainText("the agent is 6 bars ahead");
  // "Go live" goes to the newest and on.
  await expect(page.getByTestId("watch-newest")).toHaveText("Go live");
  await page.getByTestId("watch-newest").click();
  await expect.poll(() => lastBar(page)).toBe(first + 6 * H);
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "false");
  await expect(page.getByTestId("replay-past")).toHaveAttribute("data-behind", "0");
});

test("the watch keys do nothing while a dialog is open", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 3);
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await page.getByTestId("indicators-button").click();
  const dialog = page.getByTestId("indicators-dialog");
  await dialog.locator('[data-testid="indicator-option"][data-id="builtin.sma"]').click();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  const row = page.getByTestId("indicator-legend-row").filter({ hasNot: page.getByTestId("indicator-agent") }).first();
  await row.hover();
  await row.getByRole("button", { name: "Settings" }).click();
  await expect(page.getByTestId("indicator-settings")).toBeVisible();
  // Off any text field, so only the guard can stop the key.
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("ArrowLeft");
  await page.keyboard.press("Space");
  await frames(page);
  expect(await lastBar(page)).toBe(first + 3 * H);
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "false");
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("indicator-settings")).toHaveCount(0);
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => lastBar(page)).toBe(first + 2 * H);
});

test("step back shows the bar before, with a level the agent erased later", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 2);
  await expect.poll(() => lastBar(page)).toBe(first + 2 * H);
  const level = await agent(page, "draw", { shape: "level", p: await closeTicks(page) }, "support");
  await agent(page, "step", 1);
  await agent(page, "erase", level);
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);
  await page.getByTestId("watch-back").click();
  await expect.poll(() => lastBar(page)).toBe(first + 2 * H);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([level]);
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "true");
  await page.getByTestId("watch-forward").click();
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);
  await expect(page.getByTestId("watch-forward")).toBeDisabled();
});

test("a click on a note shows that moment: later bars and drawings are gone until Live", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 3);
  await agent(page, "note", "the moment");
  await agent(page, "step", 5);
  await agent(page, "draw", { shape: "level", p: await closeTicks(page) }, "later");
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
  await page.getByTestId("replay-tab-notes").click();
  await page.getByTestId("replay-note-row").first().click();
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual([]);
  await expect(page.getByTestId("replay-past")).toContainText("the agent is 5 bars ahead");
  await page.getByTestId("replay-past-newest").click();
  await expect.poll(() => lastBar(page)).toBe(first + 8 * H);
  await expect.poll(async () => (await dbg(page)).marks.drawings).toEqual(["d1"]);
});

test("the watch keys: Space, ← and →, End", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 4);
  await expect.poll(() => lastBar(page)).toBe(first + 4 * H);
  await page.mouse.move(10, 10);
  await page.keyboard.press("Space");
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "true");
  // A step on its way drops the next press (a held key does not queue), so one at a time.
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await page.keyboard.press("ArrowLeft");
  await expect.poll(() => lastBar(page)).toBe(first + 2 * H);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => lastBar(page)).toBe(first + 3 * H);
  await page.keyboard.press("End");
  await expect.poll(() => lastBar(page)).toBe(first + 4 * H);
  await expect(page.getByTestId("replay-bar")).toHaveAttribute("data-paused", "false");
  expect(await counter(page, "replayWrites")).toBe(0);
});

test("a saved file reviews from its start with its note holds and ends at its last bar with the same results", async ({ page }) => {
  await openChart(page);
  const first = await watch(page);
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "Live" }).click();
  await agent(page, "step", 1);
  await agent(page, "open", "long", 1, 2 ** 52);
  await agent(page, "note", "in at the support");
  await agent(page, "step", 2);
  await agent(page, "close");
  await expect(stat(page, "trades")).toHaveText("1");
  const ids = ["trades", "win-rate", "total-r", "average-r", "profit-factor", "max-drawdown", "losing-streak"];
  const panel = await Promise.all(ids.map((id) => stat(page, id).textContent()));
  await page.getByTestId("replay-save").click();
  await expect.poll(() => savedFile(page)).not.toBeNull();
  const text = (await savedFile(page))!;
  await page.getByTestId("replay-disconnect").click();
  await page.getByTestId("replay-exit").click();
  await pick(page);
  await page.getByTestId("replay-file").setInputFiles({ name: "agent.replay", mimeType: "application/json", buffer: Buffer.from(text) });
  await expect(page.getByTestId("replay-review")).toBeVisible();
  await page.getByTestId("replay-review").click();
  // At the start, paused.
  await expect(page.getByTestId("replay-agent")).toHaveText("Review · BTCUSDT 1h");
  await expect.poll(() => lastBar(page)).toBe(first);
  await expect(page.getByTestId("replay-past")).toContainText("3 bars before the end");
  await expect(page.getByTestId("watch-back")).toBeDisabled();
  await expect(page.getByTestId("watch-newest")).toHaveText("To the end");
  // Play at 1x: the note's bar holds about 2 s.
  await page.getByTestId("replay-follow-speed").click();
  await page.getByTestId("replay-follow-speed-menu").getByRole("menuitemradio", { name: "1x" }).click();
  await page.getByTestId("watch-play").click();
  await expect.poll(() => lastBar(page)).toBe(first + H);
  const noteAt = Date.now();
  await expect(page.getByTestId("replay-note")).toContainText("in at the support");
  await expect.poll(() => lastBar(page), { timeout: 6_000 }).toBe(first + 2 * H);
  expect(Date.now() - noteAt).toBeGreaterThan(1_500);
  await expect.poll(() => lastBar(page), { timeout: 6_000 }).toBe(first + 3 * H);
  await expect(page.getByTestId("watch-play")).toBeDisabled();
  expect(await Promise.all(ids.map((id) => stat(page, id).textContent()))).toEqual(panel);
  // Close review: the whole file again, its own bar back.
  await page.getByTestId("review-close").click();
  await expect(page.getByTestId("replay-step")).toBeVisible();
  expect(await Promise.all(ids.map((id) => stat(page, id).textContent()))).toEqual(panel);
});

test("the marker tooltip stays inside the chart with many long notes on one bar", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 640 });
  await openChart(page);
  await watch(page);
  const long = "A long piece of reasoning. ".repeat(23);
  for (let i = 0; i < 4; i++) await agent(page, "note", `${i + 1}. ${long}`);
  await expect(page.getByTestId("replay-note")).toBeVisible();
  await frames(page);
  const box = (await page.getByTestId("chart").boundingBox())!;
  const mk = (await dbg(page)).noteMarkers.at(-1)!;
  await page.mouse.move(box.x + mk.x, box.y + mk.y);
  const tip = page.getByTestId("marks-tip");
  await expect(tip).toBeVisible();
  await expect(tip.getByTestId("marks-tip-more")).toContainText("more in Notes");
  await expect(async () => {
    const t = (await tip.boundingBox())!;
    expect(t.y).toBeGreaterThanOrEqual(box.y);
    expect(t.y + t.height).toBeLessThanOrEqual(box.y + box.height);
    expect(t.x).toBeGreaterThanOrEqual(box.x);
    expect(t.x + t.width).toBeLessThanOrEqual(box.x + box.width);
    expect(t.height).toBeLessThanOrEqual(0.6 * box.height + 1);
  }).toPass({ timeout: 3_000 });
});
