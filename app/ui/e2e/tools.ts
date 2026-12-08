import type { Page } from "@playwright/test";

/** The rail button of a tool's group while it shows that tool. */
export const toolButton = (page: Page, id: string) => page.locator(`[data-tool="${id}"]`);

/** Picks a tool from the list of its group in the rail. */
export async function pickTool(page: Page, group: string, id: string): Promise<void> {
  await page.getByTestId(`tool-more-${group}`).click();
  await page.getByTestId(`tool-menu-${group}-${id}`).click();
}
