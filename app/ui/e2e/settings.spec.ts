import { expect, test, type Page } from "@playwright/test";
import { shot } from "./shot";

// The settings window against the browser mock (src/backend/index.ts), which keeps the
// settings in localStorage under `sandchart.mock.settings`.

async function openApp(page: Page, query = "?mockLatency=10"): Promise<void> {
  await page.goto(`/${query}`);
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
}

async function storedSettings(page: Page): Promise<Record<string, unknown>> {
  return page.evaluate(() => JSON.parse(localStorage.getItem("sandchart.mock.settings") ?? "{}") as Record<string, unknown>);
}

const win = (page: Page) => page.getByTestId("settings");
const tab = (page: Page, section: string) => page.getByTestId(`settings-tab-${section}`);
const focused = (page: Page) => page.evaluate(() => document.activeElement?.getAttribute("data-testid") ?? document.activeElement?.tagName ?? null);

test("opens_with_the_button_the_shortcut_and_the_question_mark", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").click();
  await expect(win(page)).toBeVisible();
  await expect(win(page)).toHaveAttribute("aria-modal", "true");
  await expect(tab(page, "appearance")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("tab")).toHaveText(["Appearance", "Chart", "Modules", "Data and network", "Shortcuts", "About"]);
  await page.getByTestId("settings-close").click();
  await expect(win(page)).toHaveCount(0);

  await page.keyboard.press("ControlOrMeta+Comma");
  await expect(tab(page, "appearance")).toHaveAttribute("aria-selected", "true");
  // The shortcut keeps the section of an open window; ? moves it to the shortcuts.
  await tab(page, "chart").click();
  await page.keyboard.press("ControlOrMeta+Comma");
  await expect(tab(page, "chart")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Shift+Slash");
  await expect(tab(page, "shortcuts")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("Escape");
  await expect(win(page)).toHaveCount(0);

  // Also from a text field, where ? is a character.
  await page.getByTestId("symbol-button").click();
  await page.getByTestId("search").locator("input").press("ControlOrMeta+Comma");
  await expect(win(page)).toBeVisible();
});

test("theme_and_language_apply_at_once_and_are_kept", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").click();
  const theme = page.getByTestId("settings-theme");
  await expect(theme.getByRole("radio", { name: "Dark" })).toHaveAttribute("aria-checked", "true");
  await theme.getByRole("radio", { name: "Light" }).click();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(theme.getByRole("radio", { name: "Light" })).toHaveAttribute("aria-checked", "true");

  const language = page.getByTestId("settings-language");
  await expect(language.getByRole("radio", { name: "System" })).toHaveAttribute("aria-checked", "true");
  await language.getByRole("radio", { name: "Русский" }).click();
  await expect(tab(page, "appearance")).toHaveText("Вид");
  await expect(win(page)).toContainText("Изменения применяются сразу.");
  expect(await storedSettings(page)).toMatchObject({ "appearance.theme": "light", "appearance.language": "ru" });

  await page.reload();
  await expect(page.getByTestId("legend")).toHaveAttribute("data-time", /^\d+$/);
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.getByTestId("settings-button").click();
  await expect(tab(page, "about")).toHaveText("О программе");
  // Back to the system language (English in the test browser).
  await page.getByTestId("settings-language").getByRole("radio", { name: "Как в системе" }).click();
  await expect(tab(page, "about")).toHaveText("About");
});

test("the_theme_button_and_the_window_show_the_same_setting", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("theme-button").click();
  await page.getByTestId("settings-button").click();
  await expect(page.getByTestId("settings-theme").getByRole("radio", { name: "Light" })).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("settings-watchlist").click();
  await expect(page.getByTestId("settings-watchlist")).toHaveAttribute("aria-checked", "false");
  await expect(page.getByTestId("watchlist")).toHaveCount(0);
  await page.getByTestId("settings-watchlist").click();
  await expect(page.getByTestId("watchlist")).toBeVisible();
});

test("the_keyboard_moves_through_sections_and_choices_and_stays_in_the_window", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").focus();
  await page.keyboard.press("Enter");
  expect(await focused(page)).toBe("settings-tab-appearance");
  await page.keyboard.press("ArrowDown");
  await expect(tab(page, "chart")).toHaveAttribute("aria-selected", "true");
  expect(await focused(page)).toBe("settings-tab-chart");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await expect(tab(page, "about")).toHaveAttribute("aria-selected", "true");
  await page.keyboard.press("ArrowDown");
  await expect(tab(page, "appearance")).toHaveAttribute("aria-selected", "true");

  // Tab goes from the sections into the panel; the arrows change a choice.
  await page.keyboard.press("Tab");
  await expect(page.getByTestId("settings-theme").getByRole("radio", { name: "Dark" })).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.getByTestId("settings-theme").getByRole("radio", { name: "Light" })).toBeFocused();
  await page.keyboard.press("ArrowLeft");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");

  // Tab never leaves the window: the app under it is inert.
  for (let i = 0; i < 12; i++) {
    await page.keyboard.press("Tab");
    const inside = await page.evaluate(() => {
      const el = document.activeElement;
      return el === document.body || el?.closest('[data-testid="settings"]') !== null;
    });
    expect(inside, `after ${i + 1} tabs`).toBe(true);
  }
  expect(await page.locator(".topbar").evaluate((el) => (el as HTMLElement).inert)).toBe(true);

  // Esc closes it, the app works again and focus is back on the button, with its ring.
  await page.keyboard.press("Escape");
  await expect(win(page)).toHaveCount(0);
  expect(await page.locator(".topbar").evaluate((el) => (el as HTMLElement).inert)).toBe(false);
  await expect(page.getByTestId("settings-button")).toBeFocused();
  expect(await page.getByTestId("settings-button").evaluate((el) => el.matches(":focus-visible"))).toBe(true);
});

test("a_press_outside_closes_it_and_a_clicked_button_gets_focus_back_without_a_ring", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").click();
  await expect(win(page)).toBeVisible();
  await page.mouse.click(20, 500);
  await expect(win(page)).toHaveCount(0);

  // Opened with a click and closed with Esc: focus is back on the button, without a ring.
  // (WebKit does not focus a clicked button at all: nothing to give back there.)
  await page.getByTestId("settings-button").click();
  await page.keyboard.press("Escape");
  await expect(win(page)).toHaveCount(0);
  if (test.info().project.name !== "webkit") await expect(page.getByTestId("settings-button")).toBeFocused();
  expect(await page.evaluate(() => getComputedStyle(document.activeElement as Element).outlineStyle)).toBe("none");
});

test("the_chart_section_changes_the_magnet_and_the_replay_choices", async ({ page }) => {
  await openApp(page);
  await page.getByTestId("settings-button").click();
  await tab(page, "chart").click();
  const magnet = page.getByTestId("settings-magnet");
  await expect(magnet).toHaveAttribute("aria-checked", "false");
  await magnet.click();
  await expect(magnet).toHaveAttribute("aria-checked", "true");
  await page.getByTestId("settings-qty-mode").getByRole("radio", { name: "Amount" }).click();
  await page.getByTestId("settings-results-collapsed").click();
  expect(await storedSettings(page)).toMatchObject({ "chart.magnet": true, "replay.qtyMode": "quote", "replay.resultsCollapsed": true });
  await page.keyboard.press("Escape");
  // The toolbar's magnet is the same switch.
  await expect(page.getByTestId("tool-magnet")).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("Alt+KeyM");
  await page.getByTestId("settings-button").click();
  await tab(page, "chart").click();
  await expect(page.getByTestId("settings-magnet")).toHaveAttribute("aria-checked", "false");
});

test("about_checks_for_updates_and_keeps_the_automatic_check", async ({ page }) => {
  await openApp(page, "?mockLatency=10&mockUpdateDelay=600000");
  await page.getByTestId("settings-button").click();
  await tab(page, "about").click();
  await expect(win(page)).toContainText(/Sandchart \d+\.\d+\.\d+/);
  await page.getByTestId("settings-update-check").click();
  await expect(page.getByTestId("settings-update-status")).toHaveText("You have the latest version");
  const auto = page.getByTestId("settings-update-auto");
  await expect(auto).toHaveAttribute("aria-checked", "true");
  await auto.click();
  await expect(auto).toHaveAttribute("aria-checked", "false");
  expect(await storedSettings(page)).toMatchObject({ "updates.auto": false });
  // The version popover in the status bar shows the same switch.
  await page.keyboard.press("Escape");
  await page.getByTestId("version-button").click();
  await expect(page.getByTestId("update-auto")).toHaveAttribute("aria-checked", "false");
});

test("a_refused_write_goes_back_and_says_why", async ({ page }) => {
  await openApp(page, "?mockLatency=10&mockSettingsError=1");
  await page.getByTestId("settings-button").click();
  await page.getByTestId("settings-theme").getByRole("radio", { name: "Light" }).click();
  await expect(page.getByTestId("settings-save-error")).toHaveText("Could not save: mock: cannot save the setting");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  await expect(page.getByTestId("settings-theme").getByRole("radio", { name: "Dark" })).toHaveAttribute("aria-checked", "true");
});

const SECTIONS = ["appearance", "chart", "modules", "data", "shortcuts", "about"];
const panelFits = (page: Page) =>
  page.evaluate(() => {
    const p = document.querySelector<HTMLElement>(".settings-panel")!;
    return p.scrollHeight <= p.clientHeight;
  });

for (const lang of ["en", "ru"] as const) {
  test(`every_section_fits_on_a_usual_screen_and_a_short_one_scrolls_with_a_cue_in_${lang}`, async ({ page }, info) => {
    await page.addInitScript((l) => {
      if (localStorage.getItem("sandchart.mock.settings") === null) localStorage.setItem("sandchart.mock.settings", JSON.stringify({ "appearance.language": l }));
    }, lang);
    await openApp(page);
    await page.getByTestId("settings-button").click();
    for (const s of SECTIONS) {
      await tab(page, s).click();
      expect(await panelFits(page), s).toBe(true);
    }
    await tab(page, "chart").click();
    await shot(page, info, `settings-chart-900-${lang}`);

    // A short window: the section scrolls, with a shade at the edge that has more.
    await page.setViewportSize({ width: 1280, height: 560 });
    await expect.poll(() => panelFits(page)).toBe(false);
    const bg = await page.locator(".settings-panel").evaluate((p) => getComputedStyle(p).backgroundImage);
    expect(bg.match(/linear-gradient/g)).toHaveLength(4);
    await shot(page, info, `settings-chart-560-${lang}`);
    const last = page.locator(".settings-panel .settings-row").last();
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeInViewport({ ratio: 1 });
  });
}
