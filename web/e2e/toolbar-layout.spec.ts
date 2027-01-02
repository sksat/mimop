import { chooseBoard, shareMenu, firmwareMenu } from "./app";
import { expect, test, type Page } from "@playwright/test";

/** Pairs of toolbar items that share screen area, and items that leave the toolbar. */
function toolbarCollisions(page: Page) {
  return page.getByRole("group", { name: "Emulator controls" }).evaluate((toolbar) => {
    const items = [...toolbar.querySelectorAll<HTMLElement>(
      "button, select, h1, .elf-drop-message, .tick-display, .speed-actual, .emulator-state, .boot-badge",
    )].filter(element => !element.closest("[popover]")).map((element) => ({ name: element.getAttribute("aria-label") ?? element.textContent!.trim().slice(0, 24), box: element.getBoundingClientRect() }))
      .filter(({ box }) => box.width > 1 && box.height > 1);
    const bounds = toolbar.getBoundingClientRect();
    const slack = 0.5;
    return items.flatMap((a, i) => [
      ...(a.box.left < bounds.left - slack || a.box.right > bounds.right + slack ? [`${a.name} leaves the toolbar`] : []),
      ...items.slice(i + 1).filter((b) =>
        a.box.left < b.box.right - slack && b.box.left < a.box.right - slack
        && a.box.top < b.box.bottom - slack && b.box.top < a.box.bottom - slack)
        .map((b) => `${a.name} × ${b.name}`),
    ]);
  });
}

for (const board of ["pico", "nucleo-h743zi2"]) {
  test(`toolbar items stay apart at every width on ${board}`, async ({ page }) => {
    await page.goto("/?board=pico");
    await chooseBoard(page, board);
    const check = async (state: string) => {
      for (const colorScheme of ["light","dark"] as const) {
        await page.emulateMedia({colorScheme});
        for (const width of [390, 600, 720, 768, 820, 900, 1000, 1100, 1200, 1280, 1440, 1920]) {
          await page.setViewportSize({ width, height: 900 });
          expect(await page.evaluate(()=>document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
          expect(await toolbarCollisions(page), `${state} at ${width}px`).toEqual([]);
        }
      }
    };
    await firmwareMenu(page);
    await expect(page.getByRole("heading", { name: "Samples" })).toBeVisible();
    await page.keyboard.press("Escape");
    await check("no firmware");
    await firmwareMenu(page);
    const sample = page.locator("#firmware-menu .elf-sample-row").first();
    const title = await sample.getAttribute("aria-label");
    await sample.click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await check("ready");
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
    await check("running");
    await page.setViewportSize({ width: 1440, height: 900 });
    expect(await page.locator(".emulator-state span:last-child").evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    expect(await page.locator(".share").evaluate(el => el.scrollWidth <= el.clientWidth && el.clientHeight < 44)).toBe(true);
    await firmwareMenu(page);
    await expect(page.locator("#firmware-menu .elf-sample-row[aria-current=true]")).toHaveAttribute("aria-label", title!);
    await expect(page.locator(".elf-sample-row[aria-disabled=true]")).toHaveCount(0);
    await shareMenu(page);
    await expect(page.getByRole("button", { name: "Save snapshot…" })).toBeInViewport();
  });
}

for (const width of [390, 820, 1440]) {
  test(`toolbar messages stay on screen at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/?board=pico");
    await firmwareMenu(page);
    await expect(page.getByRole("button", { name: "Open file…" })).toHaveAttribute("aria-disabled", "false");
    await page.keyboard.press("Escape");
    await page.getByLabel("Firmware file").setInputFiles({ name: "broken.state", mimeType: "", buffer: Buffer.from("MIMOPSAV") });
    const error = page.locator(".snapshot-error");
    await expect(error).toContainText("Truncated snapshot");
    await expect(error).toBeInViewport({ ratio: 1 });
    await page.getByRole("button", { name: "Dismiss snapshot error" }).click();

    await firmwareMenu(page);
    await page.locator("#firmware-menu .elf-sample-row").first().click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
    let release = () => {};
    const released = new Promise<void>((resolve) => { release = resolve; });
    await page.route("**/firmware/**", async (route) => { await released; await route.continue(); });
    await firmwareMenu(page);
    await page.locator("#firmware-menu .elf-sample-row").nth(1).click();
    await page.keyboard.press("Escape");
    await page.evaluate(() => {
      const transfer = new DataTransfer();
      transfer.items.add(new File(["drop"], "dropped.elf"));
      window.dispatchEvent(new DragEvent("drop", { dataTransfer: transfer }));
    });
    await expect(page.locator(".elf-drop-message")).toBeInViewport({ ratio: 1 });
    expect(await toolbarCollisions(page)).toEqual([]);
    release();
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
  });
}
