import { test, expect } from "@playwright/test";
import path from "path";
import { fileURLToPath } from "url";
import { readFile } from "fs/promises";

const firmware = path.resolve(
  path.dirname(fileURLToPath(import.meta.url)),
  "../../soc/rp2040/tests/firmware/blink_simple.elf",
);

async function dropFirmware(page: import("@playwright/test").Page, name: string) {
  const bytes = await readFile(firmware);
  await page.evaluate(
    ({ data, name }) => {
      const file = new File([new Uint8Array(data)], name);
      const transfer = new DataTransfer();
      transfer.items.add(file);
      document.body.dispatchEvent(
        new DragEvent("dragenter", { bubbles: true, dataTransfer: transfer }),
      );
      document.body.dispatchEvent(
        new DragEvent("drop", { bubbles: true, dataTransfer: transfer }),
      );
    },
    { data: [...bytes], name },
  );
}

test.beforeEach(async ({ page }) => {
  await page.goto("/");
  await page.evaluate(() => localStorage.removeItem("essiun:board"));
  await page.reload();
});

test("first run and persistent invalid file error", async ({ page }) => {
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "No firmware",
  );
  await expect(page.getByText("Load firmware to start")).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Choose ELF file" }),
  ).toBeEnabled();
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Ready",
  );
  await expect(page.getByText("blink_simple.elf")).toBeVisible();
  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Running",
  );
  await page.getByRole("button", { name: "Pause" }).click();
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Paused",
  );
  await page.getByLabel("Firmware file").setInputFiles({
    name: "bad.elf",
    mimeType: "application/octet-stream",
    buffer: Buffer.from("garbage"),
  });
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Load failed",
  );
  await expect(page.getByRole("alert")).toContainText("bad.elf");
  await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
});

test("loads a file dropped on the page", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "Choose ELF file" }),
  ).toBeEnabled();
  await dropFirmware(page, "blink_simple.elf");
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Ready",
  );
});

test("rejects a drop while running", async ({ page }) => {
  await expect(
    page.getByRole("button", { name: "Choose ELF file" }),
  ).toBeEnabled();
  await page.getByLabel("Firmware file").setInputFiles(firmware);
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Ready",
  );
  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Running",
  );
  await dropFirmware(page, "replacement.elf");
  await expect(page.locator(".status-bar").getByRole("status")).toHaveText(
    "Running",
  );
  await expect(
    page.getByRole("status").filter({
      hasText: "Pause the emulator to load other firmware",
    }),
  ).toBeVisible();
  await expect(page.getByText("blink_simple.elf", { exact: true })).toBeVisible();
  await expect(page.getByText("replacement.elf", { exact: true })).toHaveCount(0);
});
