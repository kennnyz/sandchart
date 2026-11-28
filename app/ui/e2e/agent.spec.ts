import { expect, test, type Page } from "@playwright/test";

const H = 3_600_000;

interface Debug {
  lastBarTime: number | null;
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
};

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

  // Keys do nothing (Space does not even press the top bar's Replay button, focused by the pick).
  await page.mouse.move(10, 10);
  for (const k of ["ArrowRight", "Space", "Shift+B", "Shift+S"]) await page.keyboard.press(k);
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

test("disconnect leaves a normal finished replay; save matches the panel", async ({ page }) => {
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
  await expect(page.getByTestId("replay-agent")).toHaveCount(0);
  await expect(page.getByTestId("replay-step")).toBeVisible();
  await expect(page.getByTestId("replay-exit")).toBeVisible();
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
  await expect(behind).toHaveText("");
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
  await expect(behind).toHaveText("");
  await expect(behind).toHaveAttribute("data-behind", "0");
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
    await fits(page);
    await page.getByTestId("replay-disconnect").click();
    await expect(page.getByTestId("replay-step")).toBeVisible();
    await fits(page);
  });
}

/** Every control of the replay bar is inside the bar and clear of the watchlist. */
async function fits(page: Page): Promise<void> {
  const bar = (await page.getByTestId("replay-bar").boundingBox())!;
  const side = (await page.locator(".side").boundingBox())!;
  const boxes = await page.getByTestId("replay-bar").locator("button, .replay-time, .replay-agent").evaluateAll((els) =>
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
    expect(b.right, b.id).toBeLessThanOrEqual(side.x);
  }
}
