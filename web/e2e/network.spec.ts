import { expect, test, type Page } from "@playwright/test";
import { loadExample, openFile, pause, run } from "./app";

const terminal = (page: Page, board: string) => page.getByRole("region", { name: `Terminal of ${board}` });
const text = (page: Page, board: string) => terminal(page, board).getByRole("log").or(terminal(page, board).locator("textarea[readonly]")).first();
const ready = (page: Page) => expect(page.getByRole("button", { name: "Run", exact: true })).toBeEnabled();

test("two Picos talk over their wires", async ({ page }) => {
  await page.goto("/?board=pico");
  await loadExample(page, "uart-ping-pong");
  await expect(page).toHaveURL(/project=uart-ping-pong/);
  await expect(page.locator("[data-member] [data-board-art]")).toHaveCount(2);
  await expect(page.locator(".network-wires .wire")).toHaveCount(2);
  await ready(page);
  await run(page);
  await expect(text(page, "pong")).toHaveValue(/ping 001\s+ping 002/);
  await expect(text(page, "ping")).toHaveValue(/pong 001\s+pong 002/);
  await pause(page);
  await page.getByRole("button", { name: "Reset", exact: true }).click();
  await expect(text(page, "ping")).toHaveValue("");
  await ready(page);
  await run(page);
  await expect(text(page, "ping")).toHaveValue(/^\s*pong 001/);
});

test("a board of a network moves with its wires", async ({ page }) => {
  await page.goto("/?project=uart-ping-pong");
  await ready(page);
  const board = page.locator("[data-member=pong] .pico-board-svg-wrapper");
  const wire = page.locator(".network-wires .wire").first();
  const from = (await board.boundingBox())!, before = await wire.getAttribute("d");
  await page.mouse.move(from.x + from.width / 2, from.y + from.height * 0.6);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2, from.y + from.height * 0.6 + 40, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => (await board.boundingBox())!.y - from.y).toBeGreaterThan(20);
  expect(await wire.getAttribute("d")).not.toBe(before);
  await page.getByRole("button", { name: "Reset layout" }).click();
  await expect.poll(async () => Math.abs((await board.boundingBox())!.y - from.y)).toBeLessThan(2);
});

test("two Nucleo boards exchange UDP packets, and another project opens after them", async ({ page }) => {
  await page.goto("/?project=ethernet-ping-pong");
  await ready(page);
  await expect(page.locator('.network-wires .wire[data-kind="cable"]')).toHaveCount(1);
  await run(page);
  await expect(text(page, "ping")).toHaveValue(/reply: pong 2/, { timeout: 30_000 });
  await expect(text(page, "pong")).toHaveValue(/received: ping 2/);
  // The other board goes on while this one starts again.
  await page.locator("[data-member=ping]").getByRole("button", { name: /reset/i }).click();
  await expect(text(page, "ping")).toHaveValue(/ready[^]*reply: pong 2[^]*ready[^]*reply: pong 1/, { timeout: 30_000 });
  await expect(text(page, "pong")).toHaveValue(/received: ping 2[^]*received: ping 1/);
  await page.locator("[data-member=ping] [data-jack]").click();
  const panel = page.getByRole("dialog", { name: "Ethernet" });
  await expect(panel.getByText("Cable plugged in")).toBeVisible();
  await expect(panel.getByText(/ARP/).first()).toBeVisible();
  await expect(panel.getByRole("button", { name: "Unplug cable" })).toBeDisabled();
  await page.keyboard.press("Escape");
  await loadExample(page, "press");
  await expect(page.locator(".component")).not.toHaveCount(0);
  await expect(page.locator("[data-member]")).toHaveCount(0);
  await ready(page);
});

test("a project file of several boards needs their firmware", async ({ page }) => {
  await page.goto("/?project=uart-ping-pong");
  await ready(page);
  await openFile(page, "../examples/uart-ping-pong/mimop.toml");
  await expect(page.getByRole("alert")).toContainText("Open a ZIP that contains the firmware of all boards.");
});
