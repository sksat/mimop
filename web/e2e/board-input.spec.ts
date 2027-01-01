import { loadExample, run, uartText, chooseBoard, firmwareMenu } from "./app";
import { expect, test } from "@playwright/test";
import { expectMonaco } from "./monaco";

async function loadSample(page: import("@playwright/test").Page, board: string, title: string, speed = "1") {
  await page.goto("/?board=pico");
  await chooseBoard(page, board);
  await firmwareMenu(page);
  await page.getByRole("button", { name: new RegExp(title, "i") }).first().click();
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  // A scenario replays the recorded time instruction by instruction, slower than real time.
  if (speed !== "1") await page.getByRole("combobox", { name: "Speed" }).selectOption(speed);
  await page.getByRole("button", { name: "Run", exact: true }).click();
}

test("Pico drive, recorded reset, and replay as scenario", async ({ page }) => {
  await loadSample(page, "pico", "s6|GPIO.*mirror", "0.1");
  const gp3 = page.locator('.pico-board-labels [data-pin-label="GP3"]');
  await gp3.click();
  await page.getByRole("switch", { name: "Drive high" }).click();
  await page.keyboard.press("Escape");
  await expect(gp3).toHaveAttribute("aria-label", /driven high/);
  await expect(page.locator('.pico-board-labels [data-pin-label="GP4"]')).toHaveAttribute("data-gpio-active", "true");
  await page.getByText(/Recorded inputs \(1\)/).click();
  await expect(page.getByText("GP3 high")).toBeVisible();
  await page.getByRole("button", { name: "RUN (reset)" }).click();
  await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
  await page.getByRole("button", { name: "Pause", exact: true }).click();
  await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Paused");
  const uart0 = uartText(page);
  const uartBefore = await uart0.inputValue();
  const gp4 = page.locator('.pico-board-labels [data-pin-label="GP4"]');
  const gp4Before = await gp4.getAttribute("data-gpio-active");
  const gp3Before = await gp3.getAttribute("aria-label");
  expect(gp3Before).toMatch(/driven high/);
  await page.getByText(/Recorded inputs/).click();
  await page.getByRole("button", { name: "Open as scenario" }).click();
  await expectMonaco(page);
  await expect(page.locator(".monaco-editor")).toContainText("s.gpio(3).set(true)");
  await page.getByRole("button", { name: "Run scenario" }).click();
  await expect(page.getByText("Passed", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(uart0).toHaveValue(uartBefore);
  if (gp4Before === null) await expect(gp4).not.toHaveAttribute("data-gpio-active");
  else await expect(gp4).toHaveAttribute("data-gpio-active", gp4Before);
  await expect(gp3).toHaveAttribute("aria-label", /driven high/);
});

test("UNO D2 drive and keyboard Space", async ({ page }) => {
  await loadSample(page, "arduino-uno", "scenario.*uno|uno.*button");
  const d2 = page.locator('.pico-board-labels [role="button"][aria-label^="D2:"]');
  await d2.click();
  await page.getByRole("switch", { name: "Drive high" }).click();
  await page.keyboard.press("Escape");
  await expect(d2).toHaveAttribute("aria-label", /driven high/);
  await expect(page.getByText(/D13 LED: ON/)).toBeVisible();
  await d2.focus();
  await page.keyboard.press("Space");
  await page.getByRole("switch", { name: "Drive high" }).click();
  await page.keyboard.press("Escape");
  await expect(d2).toHaveAttribute("aria-label", /driven low/);
  await expect(page.getByText(/Recorded inputs \(2\)/)).toBeVisible();
});

test.describe("phone viewport", () => {
  test.use({ viewport: { width: 390, height: 844 } });
  test("Pico pin panel has touch sized controls without horizontal overflow", async ({ page }) => {
    await loadSample(page, "pico", "s6|GPIO.*mirror");
    const gp3 = page.locator('[data-pin-label="GP3"]');
    await gp3.click();
    const level = page.getByRole("switch", { name: "Drive high" });
    await level.click();
    await expect(gp3).toHaveAttribute("aria-label", /driven high/);
    await expect(page.locator('.pico-board-labels [data-pin-label="GP4"]')).toHaveAttribute("data-gpio-active", "true");
    for (const button of [level, page.getByRole("button", { name: "RUN (reset)" })]) {
      const box = await button.boundingBox();
      expect(box).not.toBeNull();
      expect(box!.width).toBeGreaterThanOrEqual(44);
      expect(box!.height).toBeGreaterThanOrEqual(44);
    }
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390);
  });
});

for (const [board, sample, banner] of [
  ["nucleo-f411re", "nucleo-uart-irq", "IRQ ready"],
  ["nucleo-h743zi2", "h743-blink", "clock400"],
  ["xiao-rp2040", "rp2040-uart-echo", "port0 ready"],
  ["arduino-uno", "uno-uart-hello", "Hello"],
  ["arduino-nano", "nano-uart-hello", "Hello"],
]) {
  test(`${board} restarts the firmware from its drawn reset switch`, async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/?board=${board}`);
    await loadExample(page, sample);
    await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Ready");
    await run(page);
    await expect(uartText(page)).toHaveValue(new RegExp(banner), { timeout: 15000 });
    const reset = page.locator(".workbench-sidebar svg").getByRole("button", { name: "RESET", exact: true });
    await expect(reset).toBeInViewport({ ratio: 1 });
    await reset.click();
    await expect(uartText(page)).toHaveValue(new RegExp(`${banner}.*${banner}`, "s"), { timeout: 15000 });
  });
}

for (const board of ["nucleo-f411re", "nucleo-h743zi2", "xiao-rp2040", "blue-pill", "arduino-uno"]) {
  test(`${board} switches have touch space on a phone`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await page.goto(`/?board=${board}`);
    const switches = page.locator(".workbench-sidebar svg .board-switch:not([data-jack])");
    await expect(switches).toHaveCount({ "nucleo-f411re": 2, "nucleo-h743zi2": 3, "arduino-uno": 1 }[board] ?? 2);
    for (const control of await switches.all()) {
      const hits = await control.evaluate(el => {
        const box = el.getBoundingClientRect();
        const x = box.x + box.width / 2;
        const y = box.y + box.height / 2;
        const around = (distance: number) => [-distance, distance].flatMap(dx => [-distance, distance]
          .map(dy => document.elementFromPoint(x + dx, y + dy)));
        // A pin label or a second switch next to it keeps its own area.
        return around(12).every(hit => el.contains(hit)) &&
          around(21).every(hit => el.contains(hit) || !!hit?.closest("[data-pin-label], .board-switch"));
      });
      expect(hits).toBe(true);
    }
  });
}

test("all Pico header GPIOs have keyboard and accessible panel controls", async ({ page }) => {
  await loadSample(page, "pico", "s6|GPIO.*mirror");
  await page.locator(".board-scroll").focus();
  const seen: string[] = [];
  for (let i = 0; i < 30 && seen.length < 27; i++) {
    await page.keyboard.press("Tab");
    const pin = page.locator("[data-gpio]:focus");
    if (!await pin.count()) continue;
    const name = (await pin.getAttribute("data-pin-label"))!;
    await expect(pin).toHaveAccessibleName(new RegExp("^" + name + ":"));
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name, exact: true })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("button", { name: new RegExp("^" + name + ":") })).toBeFocused();
    seen.push(name);
  }
  expect(new Set(seen)).toEqual(new Set([...Array.from({ length: 23 }, (_, i) => "GP" + i), "GP26", "GP27", "GP28", "VSYS"]));
});

test("both Nucleo header views expose every enabled pin to the keyboard", async ({ page }) => {
  await page.goto("/?board=nucleo-f411re");
  await loadExample(page, "nucleo-uart-irq");
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  for (const view of ["morpho", "Arduino"]) {
    if (view === "Arduino") await page.getByRole("button", { name: "Show Arduino" }).click();
    const pins = page.locator('[data-gpio][aria-disabled=false]');
    expect(await pins.count()).toBeGreaterThan(10);
    for (const pin of await pins.all()) {
      const name = (await pin.getAttribute("data-pin-label"))!;
      await expect(pin).toHaveAttribute("tabindex", "0");
      await expect(pin).toHaveAccessibleName(name + ": released. Open inputs");
      await pin.press("Enter");
      await expect(page.getByRole("dialog", { name, exact: true })).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(pin).toBeFocused();
    }
  }
});
