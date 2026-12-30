import { terminalScreen, loadExample, run, pause, uartText, boardButton, chooseBoard } from "./app";
import { expect, test } from "@playwright/test";

test("Blink starts in one action with the open terminal", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator(".workbench:not([inert])")).toBeVisible();
  await page.getByRole("button", { name: "Run Blink" }).press("Enter");
  await expect(page.getByRole("button", { name: "Pause" })).toBeFocused();
  await expect(page.getByRole("combobox", { name: "Speed" })).toHaveValue("1");
  await expect(page.locator(".dock")).toHaveCSS("width", "600px");
  await expect(page.locator(".terminal-screen .xterm-cursor")).toBeVisible();
  await expect(page.locator("#ports")).toHaveCSS("background-color", "rgb(21, 24, 29)");
  await expect.poll(() => terminalScreen(page)).toBe("");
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
  await page.getByRole("button", { name: "UART1" }).click();
  await expect.poll(() => terminalScreen(page)).toContain("port1 ready");
  const bottom = () => page.locator(".xterm-rows > div").last().evaluate(el => el.getBoundingClientRect().bottom);
  const before = await bottom();
  const cpu = page.getByRole("button", { name: "CPU", exact: true });
  await cpu.click();
  await expect(page.getByRole("tab", { name: "Registers" })).toBeVisible();
  // Whole rows fill the panel, so the remainder of its height may move them by less than a row.
  const row = await page.locator(".xterm-rows > div").last().evaluate(el => el.getBoundingClientRect().height);
  await expect.poll(async () => Math.abs(await bottom() - before)).toBeLessThan(row);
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
  await expect(page.locator("#firmware-menu .elf-sample-row").first()).toBeVisible();
  await expect(page.getByRole("button", { name: "Open file…" })).toBeVisible();
  await expect(page.locator("#firmware-menu button:not(.elf-sample-row)")).toHaveCount(1);
  await page.keyboard.press("Escape");
  await click("Settings");
  await expect(page.getByRole("dialog")).toContainText("MMIO");
  await expect(page.getByRole("link", { name: "Source" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Settings" })).toBeFocused();
  await click("Share");
  await expect(page.getByRole("button", { name: "Save snapshot" })).toBeVisible();
  await expect(page.getByLabel("Include snapshot")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Add component" })).toBeEnabled();
  await page.locator(".recorded-inputs summary").click();
  for (const name of ["Copy TOML", "Download .toml", "Open as scenario"]) {
    await expect(page.getByRole("button", { name })).toBeVisible();
  }
  await page.locator(".recorded-inputs summary").click();
  await click("Peripherals");
  await page.getByRole("tab", { name: "DMA" }).click();
  await page.getByRole("tab", { name: "PIO" }).click();
  await click("CPU");
  await expect(page.getByRole("tab", { name: "Registers" })).toHaveAttribute("aria-selected", "true");
  await page.getByRole("tab", { name: "Profile" }).click();
  await click("Memory");
  await expect(page.getByRole("region", { name: "Memory map" })).toBeVisible();
  await click("Scenario");
  await expect(page.getByRole("button", { name: "Run scenario" })).toBeVisible();
});

test("memory map follows the loaded firmware", async ({ page }) => {
  await page.goto("/?board=nucleo-f411re");
  await expect(page.locator(".workbench:not([inert])")).toBeVisible();
  await page.getByLabel("Firmware file").setInputFiles("public/firmware/zephyr-nucleo-f411re-philosophers.elf");
  await page.getByRole("button", { name: "Memory", exact: true }).click();
  const map = page.getByRole("region", { name: "Memory map" });
  await expect(map.getByText("18.8 KB of 512 KB used")).toBeVisible();
  await expect(map.getByTitle(/^pc 0x0800/)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(map).toBeHidden();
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
      await expect(page.locator(".terminal-size")).toHaveText(/^80 × /);
      await expect(board).toBeVisible();
      await expect(page.locator(".dock")).toHaveCSS("width", width < 1200 ? "580px" : "600px");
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

test("direct UART keys run a Zephyr shell command and Tab can leave the terminal", async ({ page }) => {
  await page.goto("/?board=nucleo-f411re");
  await loadExample(page, "zephyr-nucleo-f411re-shell");
  await run(page);
  await expect.poll(() => terminalScreen(page), { timeout: 15000 }).toContain("uart:~$");
  const input = page.getByLabel("UART0 terminal", { exact: true });
  await page.locator(".terminal-screen").click();
  await expect(input).toBeFocused();
  await page.keyboard.type("kernel version");
  await page.keyboard.press("Enter");
  await expect.poll(() => terminalScreen(page), { timeout: 15000 }).toContain("Zephyr version 4.5.1");
  await page.keyboard.press("Control+m");
  await page.keyboard.press("Tab");
  await expect(input).toBeFocused();
  await page.keyboard.press("Control+m");
  await page.keyboard.press("Tab");
  await expect(input).not.toBeFocused();
});

test("Zephyr philosophers updates six rows in place", async ({ page }) => {
  await page.goto("/?board=nucleo-f411re");
  await loadExample(page, "zephyr-nucleo-f411re-philosophers");
  await run(page);
  const states = async () => {
    const text = await terminalScreen(page);
    const lines = text.split("\n").filter(row => row.startsWith("Philosopher "));
    if (lines.length !== 6 || !lines.every((row, i) => row.startsWith("Philosopher " + i + " "))) return "";
    if (text.includes("\x1b") || /\[\d+;1H|\[2J/.test(text)) return "";
    return lines.join("\n");
  };
  await expect.poll(states, { timeout: 15000 }).toContain("EATING");
  const before = await states();
  await expect.poll(async () => {
    const after = await states();
    return after.length > 0 && after !== before;
  }, { timeout: 15000 }).toBe(true);
});
