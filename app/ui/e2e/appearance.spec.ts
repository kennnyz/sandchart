import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page, type TestInfo } from "@playwright/test";

// Chart appearance (design 03): memory of the last chart, chart types, volume, candle colours,
// the countdown, images of the chart, the chart menu, the compact top bar and keyboard input.

async function openApp(page: Page, query = "?mockLatency=10"): Promise<void> {
  await page.goto(`/${query}`);
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
}

function legend(page: Page) {
  return page.getByTestId("legend");
}

/** The settings the mock has stored (the engine's table, in the app). */
async function storedSettings(page: Page): Promise<Record<string, unknown>> {
  return page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>);
}

/** A screenshot in the report and, with SANDCHART_SHOTS_DIR set, in that directory. */
export async function shot(page: Page, info: TestInfo, name: string): Promise<void> {
  await page.evaluate(() => document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => r(null)))));
  const body = await page.screenshot();
  await info.attach(name, { body, contentType: "image/png" });
  const dir = process.env.SANDCHART_SHOTS_DIR;
  if (dir) {
    mkdirSync(dir, { recursive: true });
    await page.screenshot({ path: join(dir, `${info.project.name}-${name}.png`) });
  }
}

test("the_last_pair_timeframe_and_log_scale_open_again", async ({ page }) => {
  await openApp(page);
  await page.keyboard.press("ControlOrMeta+k");
  await page.getByTestId("search-input").fill("eth");
  await page.getByTestId("search-input").press("Enter");
  await expect(legend(page)).toHaveAttribute("data-symbol", "ETHUSDT");
  await page.locator(".timeframes .tf", { hasText: /^4h$/ }).click();
  await page.locator(".log-switch").click();
  await expect.poll(() => storedSettings(page)).toMatchObject({
    "chart.lastInstrument": "mock/ETHUSDT",
    "chart.lastTimeframe": "4h",
    "chart.logScale": true,
  });
  await page.reload();
  await expect(legend(page)).toHaveAttribute("data-symbol", "ETHUSDT");
  await expect(legend(page)).toContainText("4h");
  await expect(page.locator(".log-switch")).toHaveAttribute("aria-checked", "true");
});

test("with_restore_off_the_watchlist_first_pair_opens", async ({ page }) => {
  await openApp(page);
  await page.evaluate(() => {
    const all = JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>;
    localStorage.setItem(
      "sandchart.mock.settings",
      JSON.stringify({ ...all, "chart.restoreLast": false, "chart.lastInstrument": "mock/ETHUSDT", "chart.lastTimeframe": "4h" }),
    );
  });
  await page.reload();
  await expect(legend(page)).toHaveAttribute("data-symbol", "BTCUSDT");
  await expect(legend(page)).toContainText("1h");
});

test("an_unknown_last_pair_falls_back_to_the_watchlist", async ({ page }) => {
  await openApp(page);
  await page.evaluate(() => localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "chart.lastInstrument": "mock/NOSUCHPAIR" })));
  await page.reload();
  await expect(legend(page)).toHaveAttribute("data-symbol", "BTCUSDT");
});
