import { expect, test, type Page } from "@playwright/test";

// The Modules and Data sections against the browser mock (src/backend/index.ts), which keeps
// the switches in localStorage under `sandchart.mock.modules`. The mock's pairs belong to the
// Binance module.

async function openApp(page: Page, query = ""): Promise<void> {
  await page.goto(`/${query}`);
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
}

async function openModules(page: Page): Promise<void> {
  await page.getByTestId("settings-button").click();
  await page.getByTestId("settings-tab-modules").click();
  await expect(page.getByTestId("module-binance")).toBeVisible();
}

async function seedAlert(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const alert = {
      id: "a1",
      instrument: { source: "mock", symbol: "BTCUSDT" },
      priceScale: 2,
      kind: { kind: "price", price: 1 },
      direction: "cross",
      active: true,
      createdAt: 1,
      triggeredAt: null,
      triggeredPrice: null,
    };
    if (localStorage.getItem("sandchart.mock.alerts") === null) localStorage.setItem("sandchart.mock.alerts", JSON.stringify([alert]));
  });
}

const row = (page: Page, id: string) => page.getByTestId(`module-${id}`);
const toggle = (page: Page, id: string) => page.getByTestId(`module-switch-${id}`);
const storedModules = (page: Page) => page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.modules") ?? "{}") as Record<string, boolean>);

test("lists_the_modules_with_their_hosts_and_data", async ({ page }) => {
  await openApp(page);
  await openModules(page);
  await expect(page.locator(".module")).toHaveCount(3);
  await expect(row(page, "binance")).toContainText("Binance spot");
  await expect(page.getByTestId("module-meta-binance")).toHaveText("Hosts: 10 · Candles: 200 000");
  await expect(toggle(page, "binance")).toHaveAttribute("aria-checked", "true");
  // What turning it off means is said before the click.
  await expect(row(page, "binance")).toContainText("While it is off: no live prices, alerts are paused, and the chart shows only cached candles.");
  // The update check has no switch here and no data; it contacts its host only on a check.
  await expect(row(page, "updates")).toContainText("Can't be turned off");
  await expect(row(page, "updates")).not.toContainText("Always on");
  await expect(row(page, "updates")).toContainText("by itself if “Check automatically” is on in About");
  await expect(toggle(page, "updates")).toHaveCount(0);
  await expect(page.getByTestId("module-meta-updates")).toHaveText("Hosts: 2 · Automatic check: on");

  const expand = page.getByTestId("module-expand-binance");
  await expect(expand).toHaveAttribute("aria-expanded", "false");
  await expand.click();
  await expect(expand).toHaveAttribute("aria-expanded", "true");
  const hosts = row(page, "binance").locator("tbody tr");
  await expect(hosts).toHaveCount(10);
  await expect(hosts.first()).toHaveText("data-api.binance.visionRESTPairs, candles, quotesAlways");
  await expect(row(page, "binance").locator("tbody")).toContainText("api.binance.com");
  await expect(row(page, "binance").locator("tbody")).toContainText("WS");
  // Its data is cleared only when it is off.
  await expect(page.getByTestId("module-clear-binance")).toBeDisabled();
  await expect(row(page, "binance")).toContainText("Turn the module off to clear its cached candles.");

  await page.getByTestId("module-expand-updates").click();
  await expect(row(page, "updates").locator("tbody tr")).toHaveCount(2);
  await expect(page.getByTestId("module-clear-updates")).toHaveCount(0);
});

test("a_module_that_is_off_stops_its_pairs_everywhere_and_comes_back", async ({ page }) => {
  await seedAlert(page);
  await openApp(page);
  await expect(page.getByTestId("status-line")).not.toContainText("module off");
  await expect(page.getByTestId("alert-row")).toContainText("Active");
  await openModules(page);
  await toggle(page, "binance").click();
  await expect(toggle(page, "binance")).toHaveAttribute("aria-checked", "false");
  await expect(row(page, "binance")).toHaveAttribute("data-enabled", "false");
  expect(await storedModules(page)).toEqual({ binance: false });
  await page.keyboard.press("Escape");

  // The chart keeps its cached candles and says why nothing moves.
  const banner = page.getByTestId("module-off");
  await expect(banner).toContainText("The Binance spot module is off. The chart shows cached candles.");
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
  await expect(page.getByTestId("status-line")).toContainText("module off");
  for (const r of await page.getByTestId("watchlist-row").all()) await expect(r).toHaveAttribute("data-off", "true");
  await expect(page.getByTestId("alert-row")).toContainText("Paused: module off");
  // The top bar does not call a module that is off live.
  await expect(page.getByTestId("connection")).toHaveText("Module off");
  await expect(page.getByTestId("connection").locator(".dot")).toHaveAttribute("data-state", "off");

  // The search says why it has no pairs, and leads to the switch.
  await page.getByTestId("symbol-button").click();
  await expect(page.getByTestId("search-off")).toContainText("Pairs are unavailable: the Binance spot module is off.");
  await expect(page.getByTestId("search")).not.toContainText("No pairs match");
  await expect(page.getByTestId("search")).not.toContainText("0 pairs");
  await page.getByTestId("search-off-settings").click();
  await expect(page.getByTestId("search")).toHaveCount(0);
  await expect(page.getByTestId("settings-tab-modules")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Escape");

  // The state is kept over a reload.
  await page.reload();
  await expect(banner).toBeVisible();
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);

  // The banner opens the settings on the modules; on again, everything is live.
  await page.getByTestId("module-off-settings").click();
  await expect(page.getByTestId("settings-tab-modules")).toHaveAttribute("aria-selected", "true");
  await toggle(page, "binance").click();
  await expect(toggle(page, "binance")).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await expect(banner).toHaveCount(0);
  await expect(page.getByTestId("status-line")).not.toContainText("module off");
  await expect(page.getByTestId("watchlist-row").first()).not.toHaveAttribute("data-off", "true");
  await expect(page.getByTestId("alert-row")).toContainText("Active");
  expect(await storedModules(page)).toEqual({ binance: true });
});

test("with_no_module_on_at_startup_the_app_says_so_instead_of_loading", async ({ page }) => {
  await page.addInitScript(() => {
    if (localStorage.getItem("sandchart.mock.modules") === null) localStorage.setItem("sandchart.mock.modules", JSON.stringify({ binance: false }));
  });
  // An empty watchlist, as on a first run: there is no pair to open and no list to wait for.
  await page.goto("/?mockLatency=10&mockWatchlist=&mockSyncDelay=400");
  const start = page.getByTestId("start-module-off");
  await expect(start).toContainText("The Binance spot module is off");
  await expect(start).toContainText("Turn it on to load pairs and candles.");
  await expect(page.getByTestId("loading")).toHaveCount(0);
  await expect(page.getByTestId("connection")).toHaveText("Module off");
  await expect(page.getByTestId("status-line")).toContainText("module off");

  // Its button opens the settings on the modules; turned on, the list is synced and the default pair opens.
  await page.getByTestId("start-module-off-settings").click();
  await expect(page.getByTestId("settings-tab-modules")).toHaveAttribute("aria-selected", "true");
  await toggle(page, "binance").click();
  await page.keyboard.press("Escape");
  await expect(start).toHaveCount(0);
  await expect(page.getByTestId("symbol-button")).toContainText("BTCUSDT");
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
});

test("clears_the_data_of_a_module_that_is_off_after_a_confirmation", async ({ page }) => {
  await openApp(page);
  await openModules(page);
  await toggle(page, "binance").click();
  await page.getByTestId("module-expand-binance").click();
  const clear = page.getByTestId("module-clear-binance");
  await expect(clear).toBeEnabled();
  await clear.click();
  const ask = page.getByTestId("module-clear-ask-binance");
  await expect(ask).toContainText("Delete the cached candles of Binance spot?");
  await expect(ask).toContainText("Candles to delete: 200 000.");
  // Enter must not delete: the focus is on Cancel.
  await expect(page.getByTestId("module-clear-cancel-binance")).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(ask).toHaveCount(0);
  await expect(page.getByTestId("module-meta-binance")).toContainText("Candles: 200 000");
  await expect(clear).toBeFocused();

  // Esc takes the question back, not the whole window.
  await page.keyboard.press("Enter");
  await expect(ask).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(ask).toHaveCount(0);
  await expect(page.getByTestId("settings")).toBeVisible();
  await expect(clear).toBeFocused();
  await expect(page.getByTestId("module-meta-binance")).toContainText("Candles: 200 000");

  const status = page.getByTestId("module-status-binance");
  await expect(status).toHaveText("");
  await clear.click();
  await page.getByTestId("module-clear-ok-binance").click();
  await expect(page.getByTestId("module-meta-binance")).toHaveText("Hosts: 10 · No cached data");
  await expect(clear).toBeDisabled();
  // The result is announced, and the focus is on the switch, not lost with the button.
  await expect(status).toHaveText("Candles deleted: 200 000.");
  await expect(status).toHaveAttribute("aria-live", "polite");
  await expect(toggle(page, "binance")).toBeFocused();
  // The chart is empty now, and still says why.
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("module-off")).toContainText("The Binance spot module is off. No cached candles for this chart.");
  await expect(page.getByTestId("legend")).not.toHaveAttribute("data-time", /^\d+$/);

  // Turned on again, the candles are loaded anew.
  await page.getByTestId("module-off-settings").click();
  await toggle(page, "binance").click();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("module-off")).toHaveCount(0);
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
});

test("lighter_requires_consent_to_its_network_hosts", async ({ page }) => {
  await openApp(page);
  await openModules(page);
  const lighter = toggle(page, "lighter");
  await expect(lighter).toHaveAttribute("aria-checked", "false");
  await expect(page.getByTestId("module-off")).toHaveCount(0);

  await page.getByTestId("settings-tab-data").click();
  await expect(page.getByTestId("settings-allowed-hosts")).toHaveText("12");
  await page.getByTestId("settings-tab-modules").click();
  await lighter.click();
  const consent = page.getByTestId("module-consent-lighter");
  await expect(consent).toContainText("Enable Lighter?");
  await expect(row(page, "lighter").locator("tbody tr")).toHaveCount(2);
  await expect(row(page, "lighter").locator("tbody")).toContainText("mainnet.zklighter.elliot.ai");
  await expect(lighter).toHaveAttribute("aria-checked", "false");
  await page.keyboard.press("Escape");
  await expect(consent).toHaveCount(0);
  expect(await storedModules(page)).toEqual({});

  await lighter.click();
  await page.getByTestId("module-consent-ok-lighter").click();
  await expect(lighter).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("settings-tab-data").click();
  await expect(page.getByTestId("settings-allowed-hosts")).toHaveText("14");
  await page.reload();
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
  await openModules(page);
  await expect(lighter).toHaveAttribute("aria-checked", "true");
});

test("a_switch_that_fails_says_why_and_keeps_the_state", async ({ page }) => {
  await openApp(page, "?mockModuleError=1");
  await openModules(page);
  await toggle(page, "binance").click();
  // In the row of the switch that failed, in the UI's words, as an error; the engine's own after it.
  const error = page.getByTestId("module-error-binance");
  await expect(row(page, "binance").locator(error)).toHaveText("Could not turn Binance spot off. Nothing changed.Details: mock: cannot save the module state");
  await expect(error).toHaveAttribute("role", "alert");
  const colors = await page.evaluate(() => {
    const color = (sel: string) => getComputedStyle(document.querySelector(sel)!).color;
    return { error: color('[data-testid="module-error-binance"] .pop-error'), hint: color('[data-testid="module-meta-binance"]') };
  });
  expect(colors.error).not.toBe(colors.hint);
  await expect(toggle(page, "binance")).toHaveAttribute("aria-checked", "true");
  await expect(toggle(page, "binance")).toBeEnabled();
  // It does not follow the user to another section and back.
  await page.getByTestId("settings-tab-data").click();
  await expect(error).toHaveCount(0);
  await page.getByTestId("settings-tab-modules").click();
  await expect(row(page, "binance")).toBeVisible();
  await expect(error).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("module-off")).toHaveCount(0);
});

test("the_data_section_shows_the_folder_the_size_and_the_allowed_hosts", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").click();
  await page.getByTestId("settings-tab-data").click();
  await expect(page.getByTestId("settings-data-folder")).toHaveText("/Users/mock/Library/Application Support/Sandchart");
  await expect(page.getByTestId("settings-db-size")).toHaveText("46.0 MB");
  await expect(page.getByTestId("settings-allowed-hosts")).toHaveText("12");
  await page.getByTestId("settings-tab-modules").click();
  await page.getByTestId("module-switch-binance").click();
  await page.getByTestId("settings-tab-data").click();
  await expect(page.getByTestId("settings-allowed-hosts")).toHaveText("2");
});

test("a_switch_that_fails_says_so_in_russian", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": "ru" })));
  await openApp(page, "?mockModuleError=1");
  await openModules(page);
  await toggle(page, "binance").click();
  await expect(page.getByTestId("module-error-binance")).toHaveText(
    "Не удалось выключить модуль «Binance спот». Ничего не изменилось.Подробности: mock: cannot save the module state",
  );
});

test("the_modules_read_in_russian", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": "ru" })));
  await openApp(page);
  await openModules(page);
  await expect(page.getByTestId("settings-tab-modules")).toHaveText("Модули");
  await expect(page.getByTestId("module-meta-binance")).toHaveText("Хостов: 10 · Свечей: 200 000");
  await expect(row(page, "binance")).toContainText("Пока выключен: нет живых цен");
  await expect(row(page, "updates")).toContainText("Не отключается");
  await toggle(page, "binance").click();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("module-off")).toContainText("Модуль «Binance спот» выключен");
  await expect(page.getByTestId("connection")).toHaveText("Модуль выключен");
  await page.getByTestId("symbol-button").click();
  await expect(page.getByTestId("search-off")).toContainText("Пары недоступны: модуль «Binance спот» выключен.");
});
