import { expect, test, type Page } from "@playwright/test";
import { chooseBoard, loadExample, openFile, projectMenu } from "./app";
import { expectMonaco } from "./monaco";

const ready = (page: Page) => expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
const project = (page: Page) => page.locator("#project-select");

test("a reload and the copied address open the changed project", async ({ page, browser }) => {
  await page.goto("/?project=press");
  await expect(project(page)).toHaveText(/Press a button/);
  await ready(page);
  await page.waitForTimeout(600);
  expect(new URL(page.url()).hash).toBe("");

  const button = page.locator(".component").first();
  const x = (at = page) => at.locator(".component").first().evaluate(el => parseFloat((el as HTMLElement).style.left));
  const before = await x();
  await button.locator("strong").press("Shift+ArrowRight");
  await expect.poll(() => x()).toBeGreaterThan(before);
  const moved = await x();
  expect(moved - before).toBeGreaterThan(5);
  await page.getByRole("combobox", { name: /^Speed/ }).selectOption("0.5");
  await page.getByRole("button", { name: "Scenario", exact: true }).click();
  await expectMonaco(page);
  await page.locator("#scenario-seed").fill("42");
  await page.locator(".monaco-editor .view-lines").click();
  await page.keyboard.press("ControlOrMeta+A");
  await page.keyboard.insertText("// my scenario");
  await expect(page).toHaveURL(/project=press#.*seed=42/);
  await page.waitForTimeout(600);

  async function check(at: Page) {
    await ready(at);
    await expect(project(at)).toHaveText(/Press a button/);
    // The place counts from the middle of the view, which the browser rounds.
    await expect.poll(async () => Math.abs(await x(at) - moved)).toBeLessThan(2);
    await expect(at.getByRole("combobox", { name: /^Speed/ })).toHaveValue("0.5");
    if (!await at.locator("#scenario-seed").isVisible()) await at.getByRole("button", { name: "Scenario", exact: true }).click();
    await expect(at.locator("#scenario-seed")).toHaveValue("42");
    await expect(at.locator(".monaco-editor .view-lines")).toContainText("my scenario");
  }
  await page.reload();
  await check(page);
  await expect(page.getByText(/Opened from a shared link/)).toHaveCount(0);

  const context = await browser.newContext();
  try {
    const other = await context.newPage();
    await other.goto(page.url());
    await check(other);
    await expect(other.getByText(/Opened from a shared link/)).toBeVisible();
  } finally { await context.close(); }

  await projectMenu(page);
  await page.getByRole("button", { name: "New", exact: true }).click();
  const unsaved = page.getByRole("dialog").getByRole("button", { name: "Discard" });
  if (await unsaved.isVisible()) await unsaved.click();
  await expect(project(page)).toHaveText(/Untitled/);
  await expect(page).toHaveURL(/[?]board=pico#v=1&board=pico&speed=0.5$/);
});

test("removed components stay removed after a reload", async ({ page }) => {
  await page.goto("/?project=press");
  await ready(page);
  await expect(page.locator(".component")).toHaveCount(1);
  await page.getByRole("button", { name: /Add component/ }).click();
  await page.locator("#connections").getByRole("button", { name: /^Remove/ }).click();
  await expect(page.locator(".component")).toHaveCount(0);
  await expect(page).toHaveURL(/components=none/);
  await page.reload();
  await ready(page);
  await expect(project(page)).toHaveText(/Press a button/);
  await expect(page.locator(".component")).toHaveCount(0);
});

test("a board with a firmware sample survives a reload", async ({ page }) => {
  await page.goto("/?board=pico");
  await chooseBoard(page, "pico2");
  await loadExample(page, "rp2350-blink");
  await ready(page);
  await expect(page).toHaveURL(/sample=rp2350-blink/);
  await page.reload();
  await ready(page);
  await expect(page.locator(".elf-file-name")).toHaveText(/rp2350-blink/);
});

test("firmware too large for an address is asked for again", async ({ page }, testInfo) => {
  await page.goto("/?board=pico");
  await ready(page).catch(() => {});
  const manifest = await (await page.request.get("/firmware/manifest.json")).json() as { samples: { file: string; size: number }[] };
  const large = manifest.samples.filter(s => s.size > 200_000 && s.size < 4_000_000).at(0);
  test.skip(!large && !process.env.CI, "Build a large firmware sample first");
  const file = testInfo.outputPath("mine.elf");
  const { writeFile } = await import("node:fs/promises");
  await writeFile(file, await (await page.request.get("/firmware/" + large!.file)).body());
  await openFile(page, file);
  await expect(page).toHaveURL(/missing=mine\.elf/);
  await page.reload();
  const request = page.getByText(/mine\.elf did not fit in the address; open the file to continue/);
  await expect(request).toBeVisible();
  // Long enough for the page to write its address again.
  await page.waitForTimeout(1000);
  await page.reload();
  await expect(request).toBeVisible();
});
