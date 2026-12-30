import { expect, test } from "@playwright/test";
import { loadExample, run } from "./app";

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
});
