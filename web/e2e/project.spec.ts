import { expect, test } from "@playwright/test";
import { connections, loadExample, run } from "./app";

test("GamePico draws its menu at phone width", async ({page}) => {
  test.setTimeout(200_000);
  await page.setViewportSize({width:375,height:812});
  await page.goto("/?board=pico");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  test.skip(!manifest.samples.some((s:{id:string})=>s.id==="dma-cpu-gamepico"), "Build the optional GamePico sample first.");
  await loadExample(page, "dma-cpu-gamepico");
  await run(page);
  const lcd = page.getByLabel("ST7789", {exact:true});
  await expect(lcd).toBeInViewport({ratio:1});
  await expect(page.getByLabel("B press")).toBeInViewport();
  // menu.c draws the title underline, selected row and background in RGB565.
  await expect.poll(()=>lcd.evaluate((canvas:HTMLCanvasElement)=>{
    const ctx=canvas.getContext("2d")!;
    const rgb=(x:number,y:number)=>Array.from(ctx.getImageData(x,y,1,1).data.slice(0,3));
    return [rgb(56,44),rgb(33,77),rgb(10,239)];
  }),{timeout:180_000}).toEqual([[255,211,57],[41,69,140],[8,16,41]]);
  // The game takes its first reading as released, so a click right after the menu appears is lost.
  const row = (y: number) => lcd.evaluate((canvas: HTMLCanvasElement, y) =>
    Array.from(canvas.getContext("2d")!.getImageData(33, y, 1, 1).data.slice(0, 3)), y);
  await expect(async () => {
    await page.getByLabel("A down").click();
    await expect.poll(() => row(77), { timeout: 8_000 }).toEqual([8, 16, 41]);
  }).toPass({ timeout: 40_000 });
});

test("parts are wired to the board and share its zoom", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 950 });
  await page.goto("/?board=pico");
  await connections(page);
  const panel = page.getByRole("group", { name: "SPI / I2C devices" });
  for (const spec of ["button,pin=GP7,name=B", "w25q16,sck=GP18,mosi=GP19,miso=GP16,cs=GP17"]) {
    await panel.getByRole("button").last().click();
    await panel.getByLabel("Device spec").fill(spec);
    await panel.getByRole("button", { name: "Add", exact: true }).click();
    await expect(panel.locator("code").filter({ hasText: spec.split(",")[0] })).toBeVisible();
  }
  await page.keyboard.press("Escape");
  const wires = page.locator(".part-wires .wire");
  await expect(wires).toHaveCount(5);

  const box = async (selector: string) => (await page.locator(selector).first().boundingBox())!;
  const board = await box(".pico-board-svg-wrapper");
  const button = await box(".part[data-control]");
  expect(button.x + button.width).toBeLessThan(board.x + board.width / 2);
  expect((await box(".part:not([data-control])")).x).toBeGreaterThan(board.x + board.width / 2);
  // Both ends of the wire touch their pins.
  const wire = (await wires.first().boundingBox())!;
  const pin = await box('[data-pin-label="GP7"] > rect');
  expect(Math.abs(wire.x + wire.width - pin.x)).toBeLessThan(5);
  expect(Math.abs(wire.x - button.x - button.width)).toBeLessThan(5);

  await page.getByRole("button", { name: "Zoom in" }).click();
  const grown = await box(".part[data-control]");
  const grownBoard = await box(".pico-board-svg-wrapper");
  expect(grown.width / button.width).toBeCloseTo(grownBoard.width / board.width, 1);
  await page.locator(".board-scroll").press("ArrowDown");
  expect((await box(".part[data-control]")).y).toBeCloseTo(grown.y + 32, 0);
});

test("GamePico shows a stick on each side of its display, and its wiring on request", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 720 });
  await page.goto("/?board=pico");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  test.skip(!manifest.samples.some((s: { id: string }) => s.id === "dma-cpu-gamepico"), "Build the optional GamePico sample first.");
  await loadExample(page, "dma-cpu-gamepico");
  const lcd = page.getByLabel("ST7789", { exact: true });
  const sides = async () => {
    const [a, screen, b] = await Promise.all([page.getByLabel("A press"), lcd, page.getByLabel("B press")].map(async part => (await part.boundingBox())!));
    expect(a.x + a.width).toBeLessThan(screen.x);
    expect(screen.x + screen.width).toBeLessThan(b.x);
    expect(Math.abs(a.y - b.y)).toBeLessThan(2);
    expect(a.y).toBeGreaterThan(screen.y);
    expect(a.y).toBeLessThan(screen.y + screen.height);
    return a.width;
  };
  await expect(lcd).toBeVisible();
  const board = page.locator(".pico-board-svg-wrapper");
  await expect(board).toBeHidden();
  const width = await sides();
  await page.getByRole("button", { name: "Show wiring" }).click();
  await expect(board).toBeVisible();
  await expect(page.locator(".part-wires .wire")).toHaveCount(16);
  expect(await sides()).toBeLessThan(width);
  await page.getByRole("button", { name: "Parts only" }).click();
  await expect(board).toBeHidden();
});
