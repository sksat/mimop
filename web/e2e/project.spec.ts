import { expect, test } from "@playwright/test";
import { addSpec, connections, loadExample, run, shareMenu, projectMenu, openFile, saveAs } from "./app";

test("GamePico opens from another board and draws its menu at phone width", async ({page}) => {
  test.setTimeout(200_000);
  await page.setViewportSize({width:375,height:812});
  await page.goto("/?board=blue-pill");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  test.skip(!process.env.CI && !manifest.samples.some((s:{id:string})=>s.id==="dma-cpu-gamepico"), "Build the GamePico sample first.");
  await loadExample(page, "dma-cpu-gamepico");
  await expect(page.locator("#board-select")).toHaveAttribute("data-board","pico");
  await expect(page.locator(".pico-board-svg-wrapper")).toBeInViewport();
  await expect(page.getByLabel("A press")).toBeInViewport();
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

test("components are wired to the board and share its zoom", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 950 });
  await page.goto("/?board=pico");
  await connections(page);
  const panel = page.getByRole("group", { name: "Components" });
  for (const spec of ["button,pin=GP7,name=B", "w25q16,sck=GP18,mosi=GP19,miso=GP16,cs=GP17"]) {
    await addSpec(panel, spec);
  }
  await page.keyboard.press("Escape");
  const wires = page.locator(".component-wires .wire");
  // The button also connects to GND.
  await expect(wires).toHaveCount(6);

  const box = async (selector: string) => (await page.locator(selector).first().boundingBox())!;
  const board = await box(".pico-board-svg-wrapper");
  const button = await box(".component[data-control]");
  expect(button.x + button.width).toBeLessThan(board.x + board.width / 2);
  expect((await box(".component:not([data-control])")).x).toBeGreaterThan(board.x + board.width / 2);
  // Both ends of the wire touch their pins.
  const wire = (await wires.first().boundingBox())!;
  const pin = await box('[data-pin-label="GP7"] > rect');
  expect(Math.abs(wire.x + wire.width - pin.x)).toBeLessThan(5);
  expect(Math.abs(wire.x - button.x - button.width)).toBeLessThan(5);

  await page.getByRole("button", { name: "Zoom in" }).click();
  const grown = await box(".component[data-control]");
  const grownBoard = await box(".pico-board-svg-wrapper");
  expect(grown.width / button.width).toBeCloseTo(grownBoard.width / board.width, 1);
  await page.locator(".board-scroll").press("ArrowDown");
  expect((await box(".component[data-control]")).y).toBeCloseTo(grown.y + 32, 0);
});

test("GamePico shows a stick on each side of its display", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 720 });
  await page.goto("/?board=pico");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  test.skip(!process.env.CI && !manifest.samples.some((s: { id: string }) => s.id === "dma-cpu-gamepico"), "Build the GamePico sample first.");
  await loadExample(page, "dma-cpu-gamepico");
  const lcd = page.getByLabel("ST7789", { exact: true });
  const sides = async () => {
    const [a, screen, b] = await Promise.all([page.getByLabel("A press"), lcd, page.getByLabel("B press")].map(async component => (await component.boundingBox())!));
    expect(a.x + a.width).toBeLessThan(screen.x);
    expect(screen.x + screen.width).toBeLessThan(b.x);
    expect(Math.abs(a.y - b.y)).toBeLessThan(2);
    expect(a.y).toBeGreaterThan(screen.y);
    expect(a.y).toBeLessThan(screen.y + screen.height);
  };
  await expect(lcd).toBeVisible();
  const board = page.locator(".pico-board-svg-wrapper");
  await expect(board).toBeVisible();
  await expect(page.locator(".component-wires .wire")).toHaveCount(18);
  await sides();
});

test("the board and a component move on their own, and their wires follow", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 950 });
  await page.goto("/?board=pico");
  await connections(page);
  const panel = page.getByRole("group", { name: "Components" });
  // The same component twice, on the pins that the form proposes.
  for (const name of ["Push button A", "Push button B"]) {
    await panel.getByRole("button", { name: /^Push button Drives/ }).click();
    await panel.getByRole("button", { name: "Add", exact: true }).click();
    await expect(panel.getByRole("button", { name: `Remove ${name}` })).toBeVisible();
  }
  await page.keyboard.press("Escape");
  const board = page.locator(".pico-board-svg-wrapper");
  const [a, b] = ["A", "B"].map(name => page.locator(".component").filter({ has: page.locator("strong", { hasText: new RegExp(`^${name}$`) }) }));
  const box = async (element: typeof a) => (await element.boundingBox())!;
  const drag = async (element: typeof a, x: number, y: number) => {
    const { x: left, y: top, width, height } = (await element.boundingBox())!;
    await page.mouse.move(left + width / 2, top + height / 2);
    await page.mouse.down();
    await page.mouse.move(left + width / 2 + x, top + height / 2 + y, { steps: 5 });
    await page.mouse.up();
  };
  const before = { a: await box(a), b: await box(b), board: await box(board) };
  await drag(a.locator("strong"), -60, 150);
  await expect.poll(async () => Math.round((await box(a)).y - before.a.y)).toBe(150);
  // Layout rounds the position of the view to a fraction of a pixel.
  for (const [now, then] of [[await box(b), before.b], [await box(board), before.board]]) {
    expect(now.x).toBeCloseTo(then.x, 0);
    expect(now.y).toBeCloseTo(then.y, 0);
  }
  const joined = async () => {
    const wire = (await page.locator(".component-wires .wire").first().boundingBox())!;
    const component = await box(a);
    expect(Math.abs(wire.x - component.x - component.width)).toBeLessThan(5);
  };
  await joined();

  await drag(board, 90, -20);
  await expect.poll(async () => Math.round((await box(board)).x - before.board.x)).toBe(90);
  expect((await box(b)).x).toBeCloseTo(before.b.x, 0);
  await joined();

  await a.locator("strong").focus();
  const at = await box(a);
  await page.keyboard.press("Shift+ArrowDown");
  await expect.poll(async () => Math.round((await box(a)).y - at.y)).toBe(16);

  await page.getByRole("button", { name: "Reset layout" }).click();
  await expect.poll(async () => Math.round((await box(a)).y - before.a.y)).toBe(0);
  await expect(page.getByRole("button", { name: "Reset layout" })).toBeHidden();
});

test("the properties of a component open with a click and change its pin", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 950 });
  await page.goto("/?board=pico");
  await connections(page);
  await page.getByRole("button", { name: /^Push button Drives/ }).click();
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect(page.getByRole("button", { name: "Remove Push button A" })).toBeVisible();
  await page.keyboard.press("Escape");
  const component = page.locator(".component");
  const title = component.locator("strong");
  const y = async () => (await component.boundingBox())!.y;
  const dialog = page.getByRole("dialog", { name: "Push button A properties" });

  const { x, y: top } = (await title.boundingBox())!;
  const before = await y();
  await page.mouse.move(x + 2, top + 2);
  await page.mouse.down();
  await page.mouse.move(x + 2, top + 122, { steps: 5 });
  await page.mouse.up();
  await expect.poll(async () => Math.round(await y() - before)).toBe(120);
  await expect(dialog).toBeHidden();

  await component.locator("button").click();
  await expect(dialog).toBeHidden();
  await title.click();
  await expect(dialog).toContainText("GP7");
  await dialog.getByRole("button", { name: "Edit" }).click();
  await dialog.getByLabel("Pin").selectOption("GP9");
  await dialog.getByLabel("Name").fill("Fire");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(component).toHaveAttribute("data-component", "button,pin=GP9,name=Fire");
  await expect(page.getByRole("dialog", { name: "Push button Fire properties" })).toBeVisible();
  await expect.poll(async () => Math.round(await y() - before)).toBe(120);
  await expect(page.locator(".component-wires .wire")).toHaveCount(2);

  await page.keyboard.press("Escape");
  await title.press("Enter");
  await page.getByRole("button", { name: "Remove", exact: true }).click();
  await expect(component).toHaveCount(0);
});

test("console moves survive a reset and shared reload", async ({page,context}) => {
  await page.setViewportSize({width:1500,height:900});
  await page.goto("/?board=pico");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  test.skip(!process.env.CI && !manifest.samples.some((s:{id:string})=>s.id==="dma-cpu-gamepico"), "Build the GamePico sample first.");
  await loadExample(page,"dma-cpu-gamepico");
  const stick = page.locator(".component").filter({has:page.getByLabel("A press")});
  const x = () => stick.evaluate(el=>parseFloat((el as HTMLElement).style.left));
  await expect(stick).toBeVisible();
  const before = await x();
  await stick.locator("strong").press("Shift+ArrowRight");
  const moved = await x();
  expect(moved).toBeGreaterThan(before);
  await page.getByRole("button",{name:"Reset",exact:true}).click();
  await expect.poll(x).toBe(moved);
  await context.grantPermissions(["clipboard-read","clipboard-write"],{origin:new URL(page.url()).origin});
  await shareMenu(page);
  await page.getByRole("button",{name:"Copy link",exact:true}).click();
  const url = await page.evaluate(()=>navigator.clipboard.readText());
  await page.goto("about:blank");
  await page.goto(url);
  await expect.poll(x).toBe(moved);
  await page.getByRole("button",{name:"Reset layout"}).click();
  await expect.poll(x).toBe(before);
});

test("opens a catalogue manifest and reopens a saved ZIP without fetching firmware",async({page},testInfo)=>{
  await page.goto("/?board=blue-pill");
  await openFile(page,"samples/rp2040-blink/pico/mimop.toml");
  await expect(page.getByRole("button",{name:"Run",exact:true})).toBeEnabled();
  await projectMenu(page);
  const download=await saveAs(page,page.getByRole("button",{name:"Save…",exact:true}),"my blink");
  expect(download.suggestedFilename()).toBe("my blink.zip");
  const file=testInfo.outputPath("project.zip");
  await download.saveAs(file);
  await page.reload();
  await page.route("**/firmware/*.elf",route=>route.abort());
  await openFile(page,file);
  await expect(page.getByRole("button",{name:"Run",exact:true})).toBeEnabled();
});

test("project links, failed replacement, firmware edits and the unsaved dialog", async ({page})=>{
  await page.goto("/?board=blue-pill&project=press");
  const project = page.locator("#project-select");
  await expect(project).toHaveText(/Press a button/);
  await expect(page.locator("#board-select")).toHaveAttribute("data-board","pico");
  await page.route("**/nucleo-eeprom.elf",route=>route.abort(),{times:1});
  await loadExample(page,"nucleo-eeprom");
  await expect(page.getByRole("button",{name:"Try again"})).toBeVisible();
  await expect(project).toHaveText(/Press a button/);
  await loadExample(page,"rp2040-blink");
  await expect(page.locator(".component")).toHaveCount(1);
  await expect(project).toHaveAccessibleName(/unsaved changes/i);
  for (const action of ["Cancel","Save"]) {
    await project.click();
    await page.getByRole("button",{name:"New",exact:true}).click();
    const button = page.getByRole("dialog").getByRole("button",{name:action});
    await (action==="Save" ? saveAs(page,button) : button.click());
    await expect(project).toHaveText(action==="Save"?/Untitled/:/Press a button/);
  }
  await expect(page).not.toHaveURL(/project=/);
  await page.goto("/?project=press#v=1&board=blue-pill");
  await expect(page.locator("#board-select")).toHaveAttribute("data-board","blue-pill");
  await expect(project).toHaveText(/Untitled/);
});

test("offers to reload a page from before a deployment", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator("#project-select")).toBeVisible();
  await page.route("**/nucleo-eeprom.elf", route => route.fulfill({ status: 404 }));
  await loadExample(page, "nucleo-eeprom");
  await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
  const reload = page.getByRole("button", { name: "Reload", exact: true });
  await expect(reload).toHaveCount(0);
  await page.getByRole("button", { name: "Dismiss sample error" }).click();

  const entry = /src="[^"]+"(?=><\/script>\s*<\/body>)/;
  await page.route(url => url.pathname === "/", async route => {
    const response = await route.fetch();
    await route.fulfill({ response, body: (await response.text()).replace(entry, 'src="/assets/index-new.js"') });
  }, { times: 1 });
  await loadExample(page, "nucleo-eeprom");
  await expect(page.getByRole("alert")).toContainText("mimop has been updated");
  await page.unroute("**/nucleo-eeprom.elf");
  await reload.click();
  await expect(reload).toHaveCount(0);
  await loadExample(page, "nucleo-eeprom");
  await expect(page.locator("#project-select")).toHaveText(/EEPROM/);
});

test("a failed save keeps the dialog open until Discard",async({page})=>{
  await page.goto("/?project=press");
  await expect(page.locator("#project-select")).toHaveText(/Press a button/);
  await page.getByRole("button",{name:"Scenario",exact:true}).click();
  await page.locator("#scenario-seed").fill("bad");
  await loadExample(page,"nucleo-eeprom");
  const dialog=page.getByRole("dialog");
  await dialog.getByRole("button",{name:"Save…"}).click();
  await expect(dialog.getByRole("alert")).toContainText("seed");
  await dialog.getByRole("button",{name:"Discard"}).click();
  await expect(page.locator("#project-select")).toHaveText(/EEPROM/);
});

test("Welcome opens the project catalogue and starts the console", async ({page})=>{
  await page.goto("/");
  await page.getByRole("button",{name:"Projects",exact:true}).click();
  await expect(page.locator("#project-menu")).toBeVisible();
  await expect(page.locator("#project-menu [data-sample-id=press]")).toBeVisible();
  await expect(page.locator("#firmware-menu [data-sample-id=press]")).toHaveCount(0);
  await page.keyboard.press("Escape");
  const manifest = await (await page.request.get("/firmware/manifest.json")).json();
  if (manifest.samples.some((s:{id:string})=>s.id==="dma-cpu-gamepico")) {
    await page.getByRole("button",{name:"Run DMA Pico game"}).click();
    await expect(page.getByRole("button",{name:"Pause"})).toBeVisible();
    await expect(page.locator(".component")).toHaveCount(3);
  }
});

test("another project opens while firmware runs, and the logo leads back to the start page", async ({page})=>{
  await page.goto("/?board=pico");
  await loadExample(page,"rp2040-uart-echo");
  await run(page);
  await page.locator("#project-select").click();
  await page.locator("#project-menu [data-sample-id=press]").click();
  const discard = page.getByRole("button",{name:"Discard"});
  await discard.or(page.getByRole("button",{name:/^Project: (?!Untitled)/})).first().waitFor();
  if (await discard.isVisible()) await discard.click();
  await expect(page).toHaveURL(/project=press/);
  await expect(page.getByRole("status",{name:"Emulator state"})).toHaveText("Ready");
  await run(page);
  await page.getByRole("link",{name:"mimop start page"}).click();
  await expect(page.getByRole("heading",{name:/Run microcontroller/})).toBeVisible();
  await expect(page.getByRole("status",{name:"Emulator state"})).toHaveText("No firmware");
});
