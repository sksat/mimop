import { expect, test } from "@playwright/test";
import { boardButton, chooseBoard, loadExample, run, pause, uartText } from "./app";

test("Blink starts in one action with the open terminal", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".workbench:not([inert])")).toBeVisible();
  await page.getByRole("button", { name: "Run Blink" }).press("Enter");
  await expect(page.getByRole("button", { name: "Pause" })).toBeFocused();
  await expect(page.getByRole("combobox", { name: "Speed" })).toHaveValue("1");
  await expect(page.locator(".dock")).toHaveCSS("width", "600px");
  await expect(page.getByRole("button", { name: "Terminal", exact: true })).toHaveAttribute("aria-expanded", "true");
});

test("first UART output keeps the layout stable and tools preserve the last line", async ({ page }) => {
  await page.goto("/?board=pico");
  const geometry = () => page.evaluate(() =>
    ["[data-board-art]", ".dock nav", ".terminal-toggle"].map(selector => {
      const { x, y, width, height } = document.querySelector(selector)!.getBoundingClientRect();
      return { x, y, width, height };
    }));
  await expect(page.locator(".workbench:not([inert]) .terminal-toggle")).toBeVisible();
  const initial = await geometry();
  await loadExample(page, "rp2040-uart-echo");
  const terminal = page.getByRole("button", { name: "Terminal", exact: true });
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await expect(terminal).toHaveAttribute("aria-expanded", "true");
  expect(await geometry()).toEqual(initial);
  await terminal.click();
  await expect(page.locator("#ports")).toBeHidden();
  expect(await geometry()).toEqual(initial);
  await terminal.click();
  await expect(page.locator("#ports")).toBeVisible();
  expect(await geometry()).toEqual(initial);
  await run(page);
  await expect(uartText(page, 1)).toHaveValue(/port1 ready/);
  await expect(terminal).toHaveAttribute("aria-expanded", "true");
  expect(await geometry()).toEqual(initial);
  await pause(page);
  const bottom = () => uartText(page, 1).evaluate(el => el.getBoundingClientRect().bottom);
  const before = await bottom();
  const cpu = page.getByRole("button", { name: "CPU", exact: true });
  await cpu.click();
  await expect(page.getByRole("tab", { name: "CPU" })).toBeVisible();
  expect(await bottom()).toBe(before);
  await page.keyboard.press("Escape");
  await expect(cpu).toBeFocused();
  await terminal.click();
  await run(page);
  await expect(terminal).toHaveAttribute("aria-expanded", "false");
});

test("a manual collapse survives the first byte until the next load", async ({ page }) => {
  await page.goto("/?board=pico");
  await loadExample(page, "rp2040-uart-echo");
  const terminal = page.getByRole("button", { name: "Terminal", exact: true });
  await expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();
  await terminal.click();
  await run(page);
  await expect(uartText(page)).toHaveValue(/port0 ready/);
  await expect(terminal).toHaveAttribute("aria-expanded", "false");
  await pause(page);
  await loadExample(page, "rp2040-uart-echo");
  await run(page);
  await expect(terminal).toHaveAttribute("aria-expanded", "true");
});

test("firmware, settings, sharing, connections, timeline and inspection tools", async ({ page }) => {
  await page.goto("/?board=pico");
  const click = (name: string) => page.getByRole("button", { name, exact: true }).click();
  await expect(boardButton(page)).toBeVisible();
  await click("Firmware");
  await expect(page.getByRole("heading", { name: "Samples" })).toBeVisible();
  await expect(page.locator(".elf-sample-row").first()).toBeVisible();
  for (const name of ["Open ELF…", "Save state", "Load state"]) {
    await expect(page.getByRole("button", { name })).toBeVisible();
  }
  await page.keyboard.press("Escape");
  await click("Settings");
  await expect(page.getByRole("dialog")).toContainText("MMIO");
  await expect(page.getByRole("link", { name: "Source" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Settings" })).toBeFocused();
  await click("Share");
  await expect(page.getByLabel("Include current state")).toBeVisible();
  await page.keyboard.press("Escape");
  await click("Connect something");
  await expect(page.getByText("Analog inputs", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.locator(".recorded-inputs summary").click();
  for (const name of ["Copy TOML", "Download .toml", "Open as scenario"]) {
    await expect(page.getByRole("button", { name })).toBeVisible();
  }
  await page.locator(".recorded-inputs summary").click();
  await click("Peripherals");
  await page.getByRole("tab", { name: "DMA" }).click();
  await page.getByRole("tab", { name: "PIO" }).click();
  await click("More");
  await expect(page.getByRole("tab", { name: "PROFILE" })).toBeVisible();
  await click("Scenario");
  await expect(page.getByRole("button", { name: "Run scenario" })).toBeVisible();
});

for (const width of [390, 899, 900, 1024, 1199, 1200, 1280, 1440]) {
  test(`tools and terminal at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/?board=pico");
    await expect(page.locator(".workbench:not([inert])")).toBeVisible();
    if (width < 900) await page.getByRole("button", { name: "Terminal", exact: true }).click();
    await expect(page.getByRole("button", { name: /^UART0/ })).toBeVisible();
    const board = page.locator("[data-board-art]");
    if (width < 900) {
      await expect(board).toBeHidden();
    } else {
      await expect(board).toBeVisible();
      await expect(page.locator(".dock")).toHaveCSS("width", width < 1200 ? "548px" : "600px");
    }
    const scenario = page.getByRole("button", { name: "Scenario", exact: true });
    await scenario.press("Enter");
    await expect(page.getByRole("button", { name: "Close scenario" })).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(scenario).toBeFocused();
    await expect(board).toBeVisible();
    if (width < 1200) {
      await page.getByRole("button", { name: "Settings" }).click();
      await expect(page.getByRole("combobox", { name: "Speed" })).toHaveValue("1");
      await expect(page.getByRole("button", { name: "Dark" })).toBeVisible();
    }
  });
}

test("board changes keep the toolbar, timeline and dock on every frame", async ({ page }) => {
  await page.goto("/?board=pico");
  await expect(page.locator(".workbench:not([inert]) .dock")).toBeVisible();
  await page.getByRole("combobox", { name: "Speed" }).selectOption("0.5");
  await page.evaluate(() => {
    const measure = () => [".workbench-toolbar", ".timeline", ".dock", ".dock nav", ".terminal-toggle"]
      .map(selector => {
        const rect = document.querySelector(selector)?.getBoundingClientRect();
        return rect && rect.width && rect.height ? [rect.x, rect.y, rect.width, rect.height] : null;
      });
    const initial = JSON.stringify(measure());
    const failures: string[] = [];
    let art: string | undefined;
    let positions: string | undefined;
    let frame = 0;
    function check() {
      const boxes = measure();
      const board = document.querySelector<HTMLElement>("[data-board-art]");
      const next = JSON.stringify([...document.querySelectorAll(".pico-label-toggle")].map(button => {
        const { x, y } = button.getBoundingClientRect();
        return [x, y];
      }));
      if (board && art === board.dataset.boardArt && positions !== next)
        failures.push(`${art} controls moved from ${positions} to ${next}`);
      art = board?.dataset.boardArt;
      positions = next;
      if (boxes.includes(null) || JSON.stringify(boxes) !== initial || document.querySelector(".loading-screen"))
        failures.push(JSON.stringify(boxes));
      frame = requestAnimationFrame(check);
    }
    check();
    Object.assign(window, { finishCheck: () => { cancelAnimationFrame(frame); return failures; } });
  });
  for (const board of ["nucleo-f411re", "nucleo-h743zi2", "pico2", "pico"]) {
    await chooseBoard(page, board);
    await expect(page.locator(".workbench:not([inert]) #board-select")).toHaveAttribute("data-board", board);
    await expect(page.getByRole("combobox", { name: "Speed" })).toHaveValue("0.5");
  }
  const failures = await page.evaluate(async () => {
    await new Promise(requestAnimationFrame);
    return (window as Window & { finishCheck?: () => string[] }).finishCheck!();
  });
  expect(failures).toEqual([]);
});
