import { expect, test, type Page } from "@playwright/test";
import { shot } from "./shot";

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

test("a_failed_lookup_of_the_last_pair_still_opens_the_watchlist_first", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "chart.lastInstrument": "mock/ETHUSDT" })));
  await page.goto("/?mockLatency=10&mockSearchError=1");
  await expect(legend(page)).toHaveAttribute("data-symbol", "BTCUSDT");
  await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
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

async function chartBox(page: Page) {
  const box = (await page.getByTestId("chart").boundingBox())!;
  const axis = await page.evaluate(() => (window as unknown as { __sandchartDebug: { axisWidth: number } }).__sandchartDebug.axisWidth);
  return { ...box, plotW: box.width - axis };
}

for (const lang of ["en", "ru"] as const) {
  test(`the_chart_menu_sets_the_volume_and_the_scale_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    const box = await chartBox(page);
    const x = box.x + box.plotW / 2;
    const y = box.y + box.height * 0.4;
    await page.mouse.click(x, y, { button: "right" });
    const menu = page.getByTestId("chart-menu");
    await expect(menu).toBeVisible();
    // The price group first (what the "+" offers), then the volume, the scale and the settings.
    await expect(page.getByTestId("chart-menu-alert")).toBeVisible();
    await expect(page.getByTestId("chart-menu-hline")).toBeVisible();
    await expect(menu.getByRole("separator")).toHaveCount(5);
    await expect(menu.getByRole("menuitemradio")).toHaveCount(3);
    await expect(page.getByTestId("chart-menu-volume-overlay")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("chart-menu-log")).toHaveAttribute("role", "menuitemcheckbox");
    await expect(page.getByTestId("chart-menu-log")).toHaveAttribute("aria-checked", "false");
    await shot(page, info, `chart-menu-${lang}`);

    await page.getByTestId("chart-menu-volume-pane").click();
    await expect(menu).toHaveCount(0);
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.volumeMode": "pane" });
    await expect(page.getByTestId("volume-legend")).toBeVisible();

    await page.mouse.click(x, y, { button: "right" });
    await expect(page.getByTestId("chart-menu-volume-pane")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("chart-menu-log").click();
    await expect(page.locator(".log-switch")).toHaveAttribute("aria-checked", "true");

    // Alt+V hides the volume and brings it back to its pane, not over the price.
    await page.keyboard.press("Alt+KeyV");
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.volumeMode": "hidden" });
    await page.keyboard.press("Alt+KeyV");
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.volumeMode": "pane" });
    await page.mouse.click(x, y, { button: "right" });
    await page.getByTestId("chart-menu-volume-overlay").click();
    await page.keyboard.press("Alt+KeyV");
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.volumeMode": "hidden" });
    await page.keyboard.press("Alt+KeyV");
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.volumeMode": "overlay" });

    // The price axis has its own menu: auto scale and log.
    await page.mouse.click(box.x + box.plotW + 20, y, { button: "right" });
    const axis = page.getByTestId("axis-menu");
    await expect(axis).toBeVisible();
    await expect(page.getByTestId("axis-menu-autoScale")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("axis-menu-log")).toHaveAttribute("aria-checked", "true");
    await shot(page, info, `axis-menu-${lang}`);
    await page.getByTestId("axis-menu-autoScale").click();
    await expect
      .poll(() => page.evaluate(() => (window as unknown as { __sandchartDebug: { autoScale: boolean } }).__sandchartDebug.autoScale))
      .toBe(false);

    // Chart settings… opens Settings at the chart's section.
    await page.mouse.click(x, y, { button: "right" });
    await page.getByTestId("chart-menu-settings").click();
    await expect(page.getByRole("dialog")).toBeVisible();
  });
}

/** How many pixels of the base canvas have exactly the colour `hex`. */
/** "#56B683" as the computed CSS colour "rgb(86, 182, 131)". */
function rgb(hex: string): string {
  const n = parseInt(hex.slice(1), 16);
  return `rgb(${n >> 16}, ${(n >> 8) & 255}, ${n & 255})`;
}

async function pixelsOf(page: Page, hex: string): Promise<number> {
  return page.evaluate((h) => {
    const canvas = document.querySelector<HTMLCanvasElement>('[data-testid="chart"] canvas')!;
    const data = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height).data;
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
    let n = 0;
    for (let i = 0; i < data.length; i += 4) if (data[i] === r && data[i + 1] === g && data[i + 2] === b) n++;
    return n;
  }, hex);
}

for (const [theme, lang] of [["dark", "en"], ["light", "ru"]] as const) {
  test(`candle_presets_in_the_${theme}_theme`, async ({ page }, info) => {
    await page.addInitScript(
      ([th, l]) => {
        if (localStorage.getItem("sandchart.mock.settings") === null)
          localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.theme": th, "appearance.language": l }));
      },
      [theme, lang],
    );
    await openApp(page);
    // The up outline of each coloured preset is on the chart; in monochrome it is not.
    const outline = { classic: theme === "dark" ? "#56B683" : "#1E8E5A", safe: theme === "dark" ? "#6E9FD8" : "#173F7A" };
    const fallLine = { classic: theme === "dark" ? "#F18169" : "#D1493B", safe: theme === "dark" ? "#E39A3C" : "#B8650F" };
    expect(await pixelsOf(page, outline.classic)).toBe(0);
    for (const preset of ["classic", "safe"] as const) {
      await page.evaluate((p) => {
        const all = JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>;
        localStorage.setItem("sandchart.mock.settings", JSON.stringify({ ...all, "appearance.candles": p }));
      }, preset);
      await page.reload();
      await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
      await expect.poll(() => pixelsOf(page, outline[preset])).toBeGreaterThan(100);
      // A price's direction takes the preset's colours: the legend's change and the watchlist's.
      await expect(legend(page).getByText(/^\+0\.64/)).toHaveCSS("color", rgb(outline[preset]));
      await expect(page.locator(".wl-chg.rise").first()).toHaveCSS("color", rgb(outline[preset]));
      await expect(page.locator(".wl-chg.fall").first()).toHaveCSS("color", rgb(fallLine[preset]));
      await shot(page, info, `candles-${preset}-${theme}`);
    }
  });
}

for (const lang of ["en", "ru"] as const) {
  test(`settings_pick_the_candles_the_type_and_the_volume_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    await page.keyboard.press("ControlOrMeta+Comma");
    await page.getByTestId("settings-tab-appearance").click();
    await page.getByTestId("settings-candles").locator('[data-value="safe"]').click();
    await expect(page.getByTestId("candle-sample")).toHaveAttribute("data-preset", "safe");
    await expect.poll(() => storedSettings(page)).toMatchObject({ "appearance.candles": "safe" });
    await expect.poll(() => pixelsOf(page, "#6E9FD8")).toBeGreaterThan(100);
    await shot(page, info, `settings-candles-${lang}`);

    await page.getByTestId("settings-tab-chart").click();
    await page.getByTestId("settings-chart-type").locator('[data-value="bars"]').click();
    await expect.poll(() => debugType(page)).toBe("bars");
    await page.getByTestId("settings-volume").locator('[data-value="pane"]').click();
    await expect(page.getByTestId("volume-legend")).toBeVisible();
    await page.getByTestId("settings-restore-last").click();
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.type": "bars", "chart.volumeMode": "pane", "chart.restoreLast": false });
    await shot(page, info, `settings-chart-${lang}`);
  });
}

interface CountdownDebug {
  countdown: string | null;
  lastBarTime: number | null;
  overlayDraws: number;
}

async function countdownDebug(page: Page): Promise<CountdownDebug> {
  return page.evaluate(() => {
    const d = (window as unknown as { __sandchartDebug: CountdownDebug }).__sandchartDebug;
    return { countdown: d.countdown, lastBarTime: d.lastBarTime, overlayDraws: d.overlayDraws };
  });
}

for (const lang of ["en", "ru"] as const) {
  test(`the_countdown_to_the_candle_close_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    await expect.poll(async () => (await countdownDebug(page)).lastBarTime).not.toBeNull();
    const open = (await countdownDebug(page)).lastBarTime!;
    // 18 min 53 s into the hour: 41:07 to go, on the clock the mock fixes with ?now=.
    await openApp(page, `?mockLatency=10&now=${open + (18 * 60 + 53) * 1000}`);
    await expect.poll(async () => (await countdownDebug(page)).countdown).toBe("41:07");
    await shot(page, info, `countdown-1h-${lang}`);

    // Past the close with no new candle yet: no countdown rather than a stuck 00:00.
    await openApp(page, `?mockLatency=10&now=${open + 3600_000 + 5000}`);
    await expect.poll(async () => (await countdownDebug(page)).lastBarTime).toBe(open);
    await page.waitForTimeout(1200);
    expect((await countdownDebug(page)).countdown).toBeNull();
    await shot(page, info, `countdown-past-close-${lang}`);

    // A week: days and hours.
    await page.locator(".timeframes .tf", { hasText: /^1W$/ }).click();
    await expect.poll(async () => (await countdownDebug(page)).countdown).toMatch(lang === "en" ? /^\d+d \d\dh$/ : /^\d+д \d\dч$/);

    // A hidden window draws nothing more.
    await page.evaluate(() => {
      Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    // A frame already asked for may still come.
    await page.waitForTimeout(200);
    const before = (await countdownDebug(page)).overlayDraws;
    await page.waitForTimeout(2500);
    expect((await countdownDebug(page)).overlayDraws).toBe(before);
  });
}

test("the_countdown_is_off_in_the_settings_and_in_a_replay", async ({ page }) => {
  await openApp(page);
  await expect.poll(async () => (await countdownDebug(page)).lastBarTime).not.toBeNull();
  const open = (await countdownDebug(page)).lastBarTime!;
  await openApp(page, `?mockLatency=10&now=${open + 60_000}`);
  await expect.poll(async () => (await countdownDebug(page)).countdown).toBe("59:00");
  // Ticking: a frame of the overlay every second.
  const before = (await countdownDebug(page)).overlayDraws;
  await expect.poll(async () => (await countdownDebug(page)).overlayDraws, { timeout: 4000 }).toBeGreaterThan(before + 1);
  await page.getByTestId("replay-button").click();
  await expect.poll(async () => (await countdownDebug(page)).countdown).toBeNull();
  await page.keyboard.press("Escape");
  await expect.poll(async () => (await countdownDebug(page)).countdown).toBe("59:00");
  await page.evaluate(() => {
    const all = JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>;
    localStorage.setItem("sandchart.mock.settings", JSON.stringify({ ...all, "chart.countdown": false }));
  });
  await page.reload();
  await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
  await page.waitForTimeout(300);
  expect((await countdownDebug(page)).countdown).toBeNull();
});

interface SnapshotInfo {
  to: "file" | "clipboard";
  name: string;
  bytes: number;
  width: number;
  height: number;
}

/** Ticks of the mock pair (scale 2) as the chart writes them. */
function mockPrice(ticks: number): string {
  const s = String(ticks).padStart(3, "0");
  return `${s.slice(0, -2).replace(/\B(?=(\d{3})+$)/g, "\u2009")}.${s.slice(-2)}`;
}

async function lastSnapshot(page: Page): Promise<SnapshotInfo | null> {
  return page.evaluate(() => (window as unknown as { __sandchartMock: { lastSnapshot(): SnapshotInfo | null } }).__sandchartMock.lastSnapshot());
}

async function snapshotDebug(page: Page): Promise<{ text: string; size: [number, number] }> {
  return page.evaluate(() => {
    const d = (window as unknown as { __sandchartDebug: { snapshotText: string; snapshotSize: [number, number] } }).__sandchartDebug;
    return { text: d.snapshotText, size: d.snapshotSize };
  });
}

for (const lang of ["en", "ru"] as const) {
  test(`save_image_writes_a_png_with_the_legend_and_the_brand_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    // Fixed clock: 2026-11-26 23:05 UTC.
    await openApp(page, `?mockLatency=10&now=${Date.UTC(2026, 10, 26, 23, 5)}`);
    const box = await chartBox(page);
    const y = box.y + box.height * 0.4;
    // An alert at a price that shows nowhere else: the image leaves it out by default.
    await page.mouse.click(box.x + box.plotW / 2, y, { button: "right" });
    await page.getByTestId("chart-menu-alert").click();
    await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.alerts") ?? "[]").length as number)).toBe(1);

    // Away from the alert's level, which has a menu of its own.
    await page.mouse.click(box.x + box.plotW / 2, y + 80, { button: "right" });
    await page.getByTestId("chart-menu-saveImage").click();
    await expect.poll(() => lastSnapshot(page)).not.toBeNull();
    const snap = (await lastSnapshot(page))!;
    expect(snap.to).toBe("file");
    expect(snap.name).toBe("BTCUSDT-1h-2026-11-26-2305.png");
    // The chart area plus the 28 px strip, at least twice the CSS size.
    const k = snap.width / box.width;
    expect(k).toBeGreaterThanOrEqual(2);
    expect(snap.height).toBe(Math.round((box.height + 28) * k));
    await expect(page.getByTestId("status-notice")).toHaveText(
      lang === "en" ? `Saved ${snap.name} in Downloads` : `Сохранено: ${snap.name} в папке Downloads`,
    );
    await shot(page, info, `snapshot-saved-${lang}`);
    await expect(page.getByTestId("status-notice")).toHaveCount(0, { timeout: 4000 });

    const d = await snapshotDebug(page);
    expect(d.text).toContain("BTCUSDT");
    expect(d.text).toContain("Sandchart");
    expect(d.text).toContain("BTCUSDT · 1h · Mock · 2026-11-26 23:05 UTC");
    const alertPrice = await page.evaluate(() => {
      const [a] = JSON.parse(localStorage.getItem("sandchart.mock.alerts") ?? "[]") as { kind: { price: number } }[];
      return a!.kind.price;
    });
    // The alert's level label is not drawn: its price is not among the texts.
    const priceText = mockPrice(alertPrice);
    expect(d.text).not.toContain(priceText);
  });
}

test("image_settings_drop_the_brand_and_add_the_alerts", async ({ page }) => {
  await openApp(page);
  const box = await chartBox(page);
  const y = box.y + box.height * 0.4;
  await page.mouse.click(box.x + box.plotW / 2, y, { button: "right" });
  await page.getByTestId("chart-menu-alert").click();
  await expect.poll(() => page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.alerts") ?? "[]").length as number)).toBe(1);
  await page.mouse.click(box.x + box.plotW / 2, y + 80, { button: "right" });
  await page.getByTestId("chart-menu-settings").click();
  await page.getByTestId("settings-snapshot-mark").click();
  await page.getByTestId("settings-snapshot-alerts").click();
  await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.snapshotMark": false, "chart.snapshotAlerts": true });
  await page.keyboard.press("Escape");

  await page.mouse.click(box.x + box.plotW / 2, y + 80, { button: "right" });
  await page.getByTestId("chart-menu-saveImage").click();
  await expect.poll(() => lastSnapshot(page)).not.toBeNull();
  const snap = (await lastSnapshot(page))!;
  expect(snap.height).toBe(Math.round(box.height * (snap.width / box.width)));
  const d = await snapshotDebug(page);
  expect(d.text).not.toContain("Sandchart");
  const alertPrice = await page.evaluate(() => {
    const [a] = JSON.parse(localStorage.getItem("sandchart.mock.alerts") ?? "[]") as { kind: { price: number } }[];
    return a!.kind.price;
  });
  const priceText = mockPrice(alertPrice);
  expect(d.text).toContain(priceText);
});

for (const lang of ["en", "ru"] as const) {
  test(`the_camera_alt_c_and_the_menu_copy_an_image_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    const copied = lang === "en" ? "Image copied" : "Снимок скопирован";
    const camera = page.getByTestId("camera-button");
    await expect(camera).toHaveAttribute("aria-label", lang === "en" ? "Copy chart image" : "Копировать снимок графика");
    await camera.click();
    await expect(page.getByTestId("status-notice")).toHaveText(copied);
    // The camera itself answers with a check for a moment.
    await expect(camera).toHaveAttribute("data-copied", "true");
    await expect(camera).toHaveAttribute("data-copied", "false", { timeout: 4000 });
    const snap = (await lastSnapshot(page))!;
    expect(snap.to).toBe("clipboard");
    const box = await chartBox(page);
    expect(snap.height).toBe(Math.round((box.height + 28) * (snap.width / box.width)));
    await shot(page, info, `snapshot-copied-${lang}`);

    await expect(page.getByTestId("status-notice")).toHaveCount(0, { timeout: 4000 });
    const before = (await snapshotDebug(page)).size;
    await page.keyboard.press("Alt+KeyC");
    await expect(page.getByTestId("status-notice")).toHaveText(copied);
    expect((await lastSnapshot(page))!.to).toBe("clipboard");
    expect((await snapshotDebug(page)).size).toEqual(before);

    await page.mouse.click(box.x + box.plotW / 2, box.y + box.height * 0.4, { button: "right" });
    await expect(page.getByTestId("chart-menu-copyImage")).toContainText(/⌥C|Alt C/);
    await shot(page, info, `chart-menu-image-${lang}`);
    await page.getByTestId("chart-menu-saveImage").click();
    await expect.poll(async () => (await lastSnapshot(page))!.to).toBe("file");
  });
}

/** The top bar's content width against its box, and whether the labels show. */
async function topbarFit(page: Page): Promise<{ scroll: number; client: number; labels: boolean }> {
  return page.evaluate(() => {
    const bar = document.querySelector<HTMLElement>(".topbar")!;
    const label = bar.querySelector<HTMLElement>(".topbar-label")!;
    return { scroll: bar.scrollWidth, client: bar.clientWidth, labels: getComputedStyle(label).display !== "none" };
  });
}

for (const lang of ["en", "ru"] as const) {
  test(`the_top_bar_fits_from_1024_px_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    // The longest connection text, and the watchlist hidden as the narrow window has it.
    await page.setViewportSize({ width: 1024, height: 700 });
    await page.goto("/?mockLatency=10&mockConnection=reconnecting");
    await expect(page.getByTestId("symbol-button")).toContainText("BTCUSDT");
    let fit = await topbarFit(page);
    expect(fit.labels).toBe(false);
    expect(fit.scroll).toBe(fit.client);
    await expect(page.getByTestId("indicators-button")).toHaveAttribute("title", lang === "en" ? "Indicators" : "Индикаторы");
    await expect(page.getByTestId("connection")).toHaveAttribute("title", lang === "en" ? "Reconnecting" : "Переподключение");
    // The state is an icon in a target big enough to point at.
    const conn = (await page.getByTestId("connection").boundingBox())!;
    expect(Math.min(conn.width, conn.height)).toBeGreaterThanOrEqual(24);
    await expect(page.getByTestId("connection").locator(".conn-icon")).toBeVisible();
    await shot(page, info, `topbar-1024-${lang}`);
    // The same at 1179 px; from 1180 px the labels come back and still fit.
    await page.setViewportSize({ width: 1179, height: 700 });
    fit = await topbarFit(page);
    expect(fit.labels).toBe(false);
    expect(fit.scroll).toBe(fit.client);
    await page.setViewportSize({ width: 1180, height: 700 });
    fit = await topbarFit(page);
    expect(fit.labels).toBe(true);
    expect(fit.scroll).toBe(fit.client);
    await shot(page, info, `topbar-1180-${lang}`);
  });
}

/** The texts the last chart image drew, in order. */
async function snapshotTexts(page: Page): Promise<string[]> {
  return (await snapshotDebug(page)).text.split("\n");
}

for (const lang of ["en", "ru"] as const) {
  test(`the_legend_hides_candle_prices_and_indicator_values_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    // The mock keeps no indicators over a reload: the SMA starts on the chart each time.
    await openApp(page, "?mockLatency=10&mockIndicators=sma");
    const row = page.getByTestId("indicator-legend-row").first();
    await expect(row.getByTestId("indicator-value").first()).toHaveText(/\d/);
    const prices = legend(page).locator(":scope > div").nth(1);
    const open = lang === "en" ? "O " : "Откр ";
    const close = lang === "en" ? "C " : "Закр ";
    await expect(prices).toContainText(open);
    await expect(prices).toContainText(close);
    const rowTop = (await row.boundingBox())!.y;
    await page.keyboard.press("Alt+KeyC");
    await expect.poll(async () => (await snapshotTexts(page)).includes(open)).toBe(true);
    let texts = await snapshotTexts(page);
    expect(texts[texts.indexOf("SMA 20 close") + 1]).toMatch(/\d/);

    // Settings → Chart: candle prices off. The pair's title stays and the rows move up a line.
    const box = await chartBox(page);
    const x = box.x + box.plotW / 2;
    const y = box.y + box.height * 0.4;
    await page.mouse.click(x, y, { button: "right" });
    await expect(page.getByTestId("chart-menu-legendPrices")).toHaveAttribute("aria-checked", "true");
    await expect(page.getByTestId("chart-menu-legendValues")).toHaveAttribute("aria-checked", "true");
    await page.getByTestId("chart-menu-settings").click();
    await expect(page.getByTestId("settings-legend-prices")).toHaveAttribute("aria-checked", "true");
    await shot(page, info, `settings-legend-${lang}`);
    await page.getByTestId("settings-legend-prices").click();
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.legendPrices": false });
    await page.keyboard.press("Escape");
    await expect(legend(page)).toContainText("BTCUSDT");
    await expect(legend(page).locator(":scope > div")).toHaveCount(1);
    await expect(legend(page)).not.toContainText(open);
    await expect.poll(async () => Math.round((await row.boundingBox())!.y - rowTop)).toBe(-18);

    // The chart menu: indicator values off. The names and the row's buttons stay.
    await page.mouse.click(x, y, { button: "right" });
    await expect(page.getByTestId("chart-menu-legendPrices")).toHaveAttribute("aria-checked", "false");
    await page.getByTestId("chart-menu-legendValues").click();
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.legendIndicatorValues": false });
    await expect(page.getByTestId("indicator-value")).toHaveCount(0);
    await expect(row.getByTestId("indicator-title")).toHaveText("SMA 20 close");
    await expect(row.locator(".ind-action")).toHaveCount(3);
    await shot(page, info, `legend-hidden-${lang}`);

    // The image follows both switches.
    await page.keyboard.press("Alt+KeyC");
    await expect.poll(async () => (await snapshotTexts(page)).includes(open)).toBe(false);
    texts = await snapshotTexts(page);
    expect(texts).toContain("BTCUSDT");
    expect(texts).toContain("SMA 20 close");
    expect(texts).not.toContain(close);
    expect(texts[texts.indexOf("SMA 20 close") + 1] ?? "").not.toMatch(/^[-−]?[\d\u2009.,]+$/);

    // Both are kept after a reload.
    await page.reload();
    await expect(legend(page)).toHaveAttribute("data-time", /^\d+$/);
    await expect(row.getByTestId("indicator-title")).toHaveText("SMA 20 close");
    await expect(legend(page).locator(":scope > div")).toHaveCount(1);
    await expect(page.getByTestId("indicator-value")).toHaveCount(0);
    await page.mouse.click(x, y, { button: "right" });
    await expect(page.getByTestId("chart-menu-legendPrices")).toHaveAttribute("aria-checked", "false");
    await expect(page.getByTestId("chart-menu-legendValues")).toHaveAttribute("aria-checked", "false");
    await page.getByTestId("chart-menu-legendPrices").click();
    await expect(prices).toContainText(open);
    await expect.poll(async () => Math.round((await row.boundingBox())!.y - rowTop)).toBe(0);
  });

  test(`the_legend_fits_the_chart_from_1024_px_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await page.setViewportSize({ width: 1024, height: 700 });
    await openApp(page, "?mockLatency=10&mockIndicators=bollinger");
    await expect(page.getByTestId("indicator-value").first()).toHaveText(/\d/);
    // The line of prices and the indicator row end left of the price axis.
    const box = await chartBox(page);
    const right = box.x + box.plotW;
    const line = (await legend(page).locator(":scope > div").nth(1).boundingBox())!;
    expect(line.height).toBeLessThanOrEqual(18);
    const spans = legend(page).locator(":scope > div").nth(1).locator("span");
    const last = (await spans.last().boundingBox())!;
    expect(last.x + last.width).toBeLessThan(right);
    const ind = await page.getByTestId("indicator-legend-row").first().boundingBox();
    expect(ind!.x + ind!.width).toBeLessThan(right);
    await shot(page, info, `legend-1024-${lang}`);
  });
}

/** A key press of a non-Latin layout: Playwright types only what the US layout gives. */
async function pressLayout(page: Page, key: string, code: string, target: "window" | "focus" = "window", shiftKey = false): Promise<void> {
  await page.evaluate(
    ([key, code, target, shiftKey]) => {
      const at = target === "focus" ? (document.activeElement ?? document.body) : window;
      at.dispatchEvent(new KeyboardEvent("keydown", { key, code, shiftKey, bubbles: true, cancelable: true }));
    },
    [key, code, target, shiftKey] as const,
  );
}

for (const lang of ["en", "ru"] as const) {
  test(`typing_at_the_chart_searches_pairs_and_picks_a_timeframe_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    // Quick typing: every letter lands in the field, in order.
    await page.keyboard.type("eth", { delay: 0 });
    await expect(page.getByTestId("search-input")).toHaveValue("eth");
    await expect(page.getByTestId("search-row").first()).toContainText("ETHUSDT");
    await shot(page, info, `type-search-${lang}`);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("search")).toHaveCount(0);
    await expect(page.getByTestId("symbol-button")).toContainText("ETHUSDT");

    // A Russian layout: the keys at S, O, L type "ы", "щ", "д" and still search SOL.
    await pressLayout(page, "ы", "KeyS");
    await expect(page.getByTestId("search-input")).toHaveValue("s");
    await pressLayout(page, "щ", "KeyO", "focus");
    await pressLayout(page, "д", "KeyL", "focus");
    await expect(page.getByTestId("search-input")).toHaveValue("sol");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("search")).toHaveCount(0);

    // French AZERTY types digits with Shift: Shift+1 still opens the timeframe window.
    await pressLayout(page, "1", "Digit1", "window", true);
    await expect(page.getByTestId("interval-input")).toHaveValue("1");
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("interval")).toHaveCount(0);

    // A digit opens the timeframe window; a bare number is minutes.
    await page.keyboard.type("15");
    await expect(page.getByTestId("interval-input")).toHaveValue("15");
    await expect(page.getByTestId("interval-meaning")).toHaveText(lang === "en" ? "15m · 15 minutes" : "15m · 15 минут");
    await shot(page, info, `type-timeframe-${lang}`);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("interval")).toHaveCount(0);
    await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.lastTimeframe": "15m" });

    // Caps Lock leaves m a minute; Shift+M is a month; an unknown one says so and Enter does nothing.
    await page.keyboard.type("4");
    await pressLayout(page, "Р", "KeyH", "focus");
    await expect(page.getByTestId("interval-input")).toHaveValue("4h");
    await page.keyboard.press("Backspace");
    await page.keyboard.press("Shift+KeyM");
    await expect(page.getByTestId("interval-meaning")).toHaveAttribute("data-ok", "false");
    await page.keyboard.press("Backspace");
    await page.keyboard.type("5");
    await expect(page.getByTestId("interval-meaning")).toHaveText(lang === "en" ? "No such timeframe" : "Нет такого таймфрейма");
    await expect(page.getByTestId("interval-choices")).toHaveText("1m 3m 5m 15m 30m 1h 2h 4h 6h 8h 12h 1D 3D 1W 1M");
    await shot(page, info, `type-timeframe-none-${lang}`);
    await page.keyboard.press("Enter");
    await expect(page.getByTestId("interval")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByTestId("interval")).toHaveCount(0);
    await page.keyboard.type("1");
    await page.keyboard.press("Shift+KeyM");
    await expect(page.getByTestId("interval-meaning")).toHaveText(lang === "en" ? "1M · 1 month" : "1M · 1 месяц");
    // Caps Lock: an M typed without Shift is a minute.
    await page.keyboard.press("Backspace");
    await pressLayout(page, "M", "KeyM", "focus");
    await expect(page.getByTestId("interval-input")).toHaveValue("1m");
    // A typed 1D keeps its case and reads as a day.
    await page.keyboard.press("Backspace");
    await page.keyboard.press("Shift+KeyD");
    await expect(page.getByTestId("interval-input")).toHaveValue("1D");
    await expect(page.getByTestId("interval-meaning")).toHaveText(lang === "en" ? "1D · 1 day" : "1D · 1 день");
    // A click outside closes it without a change.
    await page.mouse.click(10, 400);
    await expect(page.getByTestId("interval")).toHaveCount(0);
    expect(await storedSettings(page)).toMatchObject({ "chart.lastTimeframe": "15m" });
  });
}

test("typing_stays_out_of_dialogs_menus_the_replay_and_when_off", async ({ page }) => {
  await openApp(page);
  // The indicators dialog is open with the focus on the body, as WebKit leaves it after a click.
  await page.getByTestId("indicators-button").click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("KeyB");
  await expect(page.getByTestId("search")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);

  // In a replay ⇧B still opens the ticket, and a letter with the ticket open does not search.
  await page.getByTestId("replay-button").click();
  const box = await chartBox(page);
  await page.mouse.click(box.x + box.plotW / 2, box.y + box.height / 2);
  await expect(page.getByTestId("chart")).toHaveAttribute("data-replay", "on");
  await page.keyboard.press("Shift+KeyB");
  await expect(page.getByTestId("order-ticket")).toBeVisible();
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press("KeyE");
  await expect(page.getByTestId("search")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("order-ticket")).toHaveCount(0);

  // Off in the settings: letters and digits do nothing, and the keys list leaves them out.
  await page.getByTestId("settings-button").click();
  await page.getByRole("tab", { name: "Chart" }).click();
  await page.getByTestId("settings-type-to-search").click();
  await expect.poll(() => storedSettings(page)).toMatchObject({ "chart.typeToSearch": false });
  await page.getByRole("tab", { name: "Shortcuts" }).click();
  await expect(page.getByTestId("shortcuts")).not.toContainText("A–Z");
  await page.keyboard.press("Escape");
  await page.keyboard.press("KeyE");
  await page.keyboard.press("Digit1");
  await expect(page.getByTestId("search")).toHaveCount(0);
  await expect(page.getByTestId("interval")).toHaveCount(0);
});

for (const lang of ["en", "ru"] as const) {
  test(`copying_with_no_chart_yet_says_why_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l })), lang);
    // The candles take a while: the chart is still empty.
    await page.goto("/?mockLatency=3000");
    await expect(page.getByTestId("symbol-button")).toContainText("BTCUSDT");
    await page.getByTestId("camera-button").click();
    await expect(page.getByTestId("status-notice")).toHaveText(lang === "en" ? "No chart to copy yet" : "Графика для снимка ещё нет");
    await expect(page.getByTestId("camera-button")).toHaveAttribute("data-copied", "false");
    await shot(page, info, `snapshot-no-chart-${lang}`);
  });
}

test("the_compact_connection_states_look_different", async ({ page }, info) => {
  await page.setViewportSize({ width: 1024, height: 700 });
  const looks: string[] = [];
  for (const state of ["connected", "reconnecting", "offline"] as const) {
    await page.goto(`/?mockLatency=10${state === "connected" ? "" : `&mockConnection=${state}`}`);
    const conn = page.getByTestId("connection");
    await expect(conn).toHaveAttribute("data-state", state);
    await expect(conn.locator(".conn-icon")).toBeVisible();
    looks.push(await conn.evaluate((el) => `${el.querySelector("svg")!.getAttribute("class")} ${getComputedStyle(el).color} ${getComputedStyle(el).backgroundColor}`));
    await shot(page, info, `connection-${state}-1024`);
  }
  expect(new Set(looks).size).toBe(3);
});
