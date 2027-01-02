import type { Locator, Page } from "@playwright/test";

export async function loadExample(page: Page, id: string) {
  const item = page.locator(`[data-sample-id="${id}"]`);
  await item.waitFor({state:"attached"});
  if (await item.evaluate(el=>!!el.closest("#project-menu"))) await projectMenu(page);
  else await firmwareMenu(page);
  await item.click();
}

export async function projectMenu(page: Page) {
  if (!await page.locator("#project-menu").isVisible()) await page.locator("#project-select").click();
}

export async function openFile(page: Page, file: string) {
  if (/\.(toml|zip)$/i.test(file)) {
    await projectMenu(page);
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("button",{name:"Open…",exact:true}).click();
    await (await chooser).setFiles(file);
    return;
  }
  await firmwareMenu(page);
  await page.locator("#firmware-menu .elf-choose[aria-disabled=false]").waitFor();
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("group", { name: "Emulator controls" })
    .getByRole("button", { name: "Open file…" }).click();
  await (await chooser).setFiles(file);
}

/** Save under the suggested name. Playwright cannot answer the dialog of the browser, so use the one of the page. */
export async function saveAs(page: Page, button: Locator, name?: string) {
  await page.evaluate(() => { Object.assign(window, { showSaveFilePicker: undefined }); });
  const download = page.waitForEvent("download");
  await button.click();
  const dialog = page.getByRole("dialog", { name: "Save as" });
  if (name) await dialog.getByLabel("File name").fill(name);
  await dialog.getByRole("button", { name: "Save" }).click();
  return download;
}

export function run(page: Page) {
  return page.getByRole("button", { name: "Run", exact: true }).click();
}

export function pause(page: Page) {
  return page.getByRole("button", { name: "Pause" }).click();
}

export function reset(page: Page) {
  return page.getByRole("button", { name: "Reset", exact: true }).click();
}

export function uartText(page: Page, port: number | "defmt" | "RTT" = 0) {
  const name = typeof port === "number" ? "UART" + port : port;
  return page.getByLabel(name + " output", { exact: true });
}

export function terminalScreen(page: Page) {
  return page.locator(".terminal-screen .xterm-rows > div").evaluateAll(rows =>
    rows.map(row => (row.textContent ?? "").replaceAll("\u00a0", " ").trimEnd()).join("\n").trimEnd());
}

export async function showLine(page: Page, port = 0) {
  const channel = page.getByRole("button", { name: "UART" + port, exact: true });
  if (await channel.isVisible()) await channel.click();
  const toggle = page.getByRole("button", { name: "Send line" });
  if (await toggle.getAttribute("aria-expanded") !== "true") await toggle.click();
}

export async function uartSend(page: Page, port: number, text: string) {
  await showLine(page, port);
  const input = page.getByRole("textbox", { name: `Send to UART${port}` });
  await input.fill(text);
  await input.press("Enter");
  return input;
}

export async function firmwareMenu(page: Page) {
  if (!await page.locator("#firmware-menu").isVisible()) {
    await page.getByRole("button", { name: "Firmware", exact: true }).click();
  }
}

export async function shareMenu(page: Page) {
  if (!await page.locator("#share-menu").isVisible()) {
    await page.getByRole("button", { name: "Share", exact: true }).click();
  }
}

export async function connections(page: Page) {
  if (!await page.locator("#connections").isVisible()) {
    await page.getByRole("button", { name: "Add component" }).click();
  }
}

export async function addSpec(panel: Locator, spec: string) {
  const input = panel.getByLabel("Component spec");
  if (!await input.isVisible()) await panel.getByText("Add with a CLI spec").click();
  await input.fill(spec);
  await panel.getByRole("button", { name: "Add spec" }).click();
}

export async function showTerminal(page: Page) {
  const button = page.getByRole("button", { name: "Terminal", exact: true });
  if (!await page.locator("#ports").isVisible()) await button.click();
}

export function boardButton(scope: Page | Locator) {
  return scope.getByRole("button", { name: /^Board: / });
}

export async function chooseBoard(page: Page, id: string, discard = false) {
  if (await boardButton(page).getAttribute("data-board") === id) return;
  await boardButton(page).click();
  await page.getByRole("listbox", { name: "Boards" }).locator(`[data-board="${id}"]`).click();
  if (discard) await page.getByRole("dialog").getByRole("button",{name:"Discard"}).click();
  // Fail before the test itself times out, while the page can still be captured.
  await page.locator(`#board-select[data-board="${id}"]`).waitFor({ timeout: 15_000 });
}
