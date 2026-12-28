import { expect, type Page } from "@playwright/test";

/** The dev server sends Monaco as some 240 unbundled modules, which takes longer than the default 5 s on a busy machine. */
export async function expectMonaco(page: Page) {
  await expect(page.locator(".monaco-editor")).toBeVisible({ timeout: 15_000 });
}
