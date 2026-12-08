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

async function debugType(page: Page): Promise<string> {
  return page.evaluate(() => (window as unknown as { __sandchartDebug: { chartType: string } }).__sandchartDebug.chartType);
}

test("alt_digits_pick_the_chart_type_and_it_is_kept", async ({ page }) => {
  await openApp(page);
  const button = page.getByTestId("chart-type-button");
  await expect(button).toHaveAttribute("aria-label", "Chart type: Candles");
  await page.keyboard.press("Alt+Digit3");
  await expect(button).toHaveAttribute("aria-label", "Chart type: Line");
  await expect.poll(() => debugType(page)).toBe("line");
  await page.reload();
  await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
  await expect(page.getByTestId("chart-type-button")).toHaveAttribute("data-type", "line");
  await expect.poll(() => debugType(page)).toBe("line");
});

test("the_type_menu_lists_five_types_with_their_keys", async ({ page }, info) => {
  await openApp(page);
  await page.getByTestId("chart-type-button").click();
  const menu = page.getByTestId("chart-type-menu");
  await expect(menu.getByRole("menuitemradio")).toHaveCount(5);
  await expect(page.getByTestId("chart-type-menu-candles")).toHaveAttribute("aria-checked", "true");
  await shot(page, info, "type-menu");
  await page.getByTestId("chart-type-menu-bars").click();
  await expect(menu).toBeHidden();
  await expect(page.getByTestId("chart-type-button")).toHaveAttribute("data-type", "bars");
});

test("heikin_ashi_shows_real_prices_names_itself_and_explains_once", async ({ page }, info) => {
  await openApp(page);
  const values = await legend(page).locator("div").nth(1).textContent();
  await page.keyboard.press("Alt+Digit5");
  await expect(legend(page)).toContainText("1h · Mock · Heikin Ashi");
  // The legend keeps the real O H L C of the last bar.
  await expect(legend(page).locator("div").nth(1)).toHaveText(values!);
  const notice = page.getByTestId("heikin-notice");
  await expect(notice).toContainText("Prices, alerts and fills use real prices.");
  await shot(page, info, "heikin-notice");
  await page.getByTestId("heikin-notice-dismiss").click();
  await expect(notice).toBeHidden();
  await page.reload();
  await expect(legend(page)).toContainText("Heikin Ashi");
  await expect(page.getByTestId("heikin-notice")).toBeHidden();
});

for (const lang of ["en", "ru"] as const) {
  test(`every_chart_type_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    for (const [digit, id] of [["1", "candles"], ["2", "bars"], ["3", "line"], ["4", "area"], ["5", "heikin"]] as const) {
      await page.keyboard.press(`Alt+Digit${digit}`);
      await expect.poll(() => debugType(page)).toBe(id);
      await shot(page, info, `type-${id}-${lang}`);
    }
  });
}

interface VolumeDebug {
  volumePane: { top: number; height: number } | null;
  volumeMax: number;
  panes: number;
}

async function volumeDebug(page: Page): Promise<VolumeDebug> {
  return page.evaluate(() => {
    const d = (window as unknown as { __sandchartDebug: VolumeDebug }).__sandchartDebug;
    return { volumePane: d.volumePane, volumeMax: d.volumeMax, panes: d.panes };
  });
}

for (const lang of ["en", "ru"] as const) {
  test(`volume_over_in_a_pane_and_hidden_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript(
      ([l]) => {
        if (localStorage.getItem("sandchart.mock.settings") === null)
          localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l, "chart.volumeMode": "pane" }));
      },
      [lang],
    );
    await openApp(page, "?mockLatency=10&mockIndicators=rsi");
    // The volume pane sits between the price and the RSI pane, with its own row in the legend.
    await expect.poll(async () => { const d = await volumeDebug(page); return d.panes === 1 && d.volumeMax > 0; }).toBe(true);
    const pane = await volumeDebug(page);
    expect(pane.volumePane?.height).toBe(90);
    const row = page.getByTestId("volume-legend");
    await expect(row).toContainText(lang === "en" ? "Vol" : "Об");
    const chartBox = (await page.getByTestId("chart").boundingBox())!;
    const rowBox = (await row.boundingBox())!;
    expect(Math.round(rowBox.y - chartBox.y)).toBe(pane.volumePane!.top + 4);
    await shot(page, info, `volume-pane-${lang}`);

    await page.evaluate(() => {
      const all = JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>;
      localStorage.setItem("sandchart.mock.settings", JSON.stringify({ ...all, "chart.volumeMode": "hidden" }));
    });
    await page.reload();
    await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
    await expect.poll(async () => (await volumeDebug(page)).panes).toBe(1);
    expect((await volumeDebug(page)).volumePane).toBeNull();
    await expect(page.getByTestId("volume-legend")).toHaveCount(0);
    // The legend keeps the volume number.
    await expect(legend(page)).toContainText(lang === "en" ? "V " : "Об ");
    await shot(page, info, `volume-hidden-${lang}`);
  });
}
