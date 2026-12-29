import type { Page } from "@playwright/test";

export async function loadExample(page: Page, id: string) {
  await page.getByRole("combobox", { name: "Try a sample" }).selectOption(id);
  await page.getByRole("button", { name: "Load sample" }).click();
}

export async function openFile(page: Page, file: string) {
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("group", { name: "Emulator controls" })
    .getByRole("button", { name: "Open ELF…" }).click();
  await (await chooser).setFiles(file);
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

export function uartText(page: Page, port = 0) {
  return page.getByLabel(`UART${port} Output (output)`);
}

export async function uartSend(page: Page, port: number, text: string) {
  const input = page.getByRole("textbox", { name: `Send to UART${port}` });
  await input.fill(text);
  await input.press("Enter");
  return input;
}
