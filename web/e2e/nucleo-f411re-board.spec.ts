import { expect, test } from "@playwright/test";

test.beforeEach(async ({ page }) => { await page.goto('/component-test/board-nucleo-f411re/'); });
test('renders pinout, badge, glow and high-bank overlay', async ({ page }) => {
  await expect(page.locator('[data-board-art="nucleo-f411re"]')).toBeVisible();
  await expect(page.locator('.pico-board-svg')).toContainText('NUCLEO-F411RE');
  await expect(page.locator('.board-badge')).toHaveText('ST Nucleo-F411RE');
  await expect(page.locator('[data-pin-label="D9/PC7"]')).not.toHaveAttribute('data-gpio-active', 'true');
  await page.getByRole('button', { name: 'Toggle D9' }).click();
  await expect(page.locator('[data-pin-label="D9/PC7"]')).toHaveAttribute('data-gpio-active', 'true');
  await page.getByRole('button', { name: 'Toggle LD2' }).click();
  await expect(page.locator('.nucleo-ld2')).toHaveAttribute('style', /fill: rgb\(77, 255, 91\)/);
  await expect(page.locator('.nucleo-ld2')).toHaveAttribute('style', /drop-shadow/);
});
test('B1 presses and releases, including when input disables', async ({ page }) => {
  const b1 = page.getByRole('button', { name: 'B1 (user button)' });
  await b1.dispatchEvent('pointerdown');
  await expect(page.getByLabel('B1 state')).toHaveText('pressed');
  await b1.dispatchEvent('pointerup');
  await expect(page.getByLabel('B1 state')).toHaveText('released');
  await b1.focus();
  await page.keyboard.down('Enter');
  await expect(page.getByLabel('B1 state')).toHaveText('pressed');
  await page.keyboard.up('Enter');
  await expect(page.getByLabel('B1 state')).toHaveText('released');
  await b1.dispatchEvent('pointerdown');
  await page.getByRole('button', { name: 'Toggle inputs' }).click();
  await expect(page.getByLabel('B1 state')).toHaveText('released');
});
