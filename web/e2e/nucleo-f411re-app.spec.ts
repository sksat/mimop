import { expect, test } from "@playwright/test";
import { existsSync } from "node:fs";

const sampleBuilt = existsSync('public/firmware/nucleo-uart-irq.elf');
test.skip(!sampleBuilt && !process.env.CI, 'Build samples with pnpm build:samples');
test('Nucleo interrupt sample echoes UART and responds to B1', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('combobox', { name: 'Board' }).selectOption('nucleo-f411re');
  await expect(page.locator('[data-board-art="nucleo-f411re"]')).toBeVisible();
  await page.getByRole('combobox', { name: 'Try a sample' }).selectOption('nucleo-uart-irq');
  await page.getByRole('button', { name: 'Load sample' }).click();
  await expect(page.getByRole('status', { name: 'Emulator state' })).toHaveText('Ready');
  await page.getByRole('button', { name: 'Run', exact: true }).click();
  const output = page.getByRole('textbox', { name: 'UART0 Output (output)' });
  await expect(output).toHaveValue(/IRQ ready/, { timeout: 15000 });
  const input = page.getByRole('textbox', { name: 'Send to UART0' });
  await input.fill('hello');
  await input.press('Enter');
  await expect(output).toHaveValue(/hello/, { timeout: 15000 });
  const b1 = page.getByRole('button', { name: 'B1 (user button)' });
  await b1.dispatchEvent('pointerdown');
  await expect(output).toHaveValue(/hello[\s\S]*B$/, { timeout: 15000 });
  const pressedOutput = await output.inputValue();
  await b1.dispatchEvent('pointerup');
  await page.waitForTimeout(300);
  await expect(output).toHaveValue(pressedOutput);
});
