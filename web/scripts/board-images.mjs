// Redraw the pictures in docs/boards.md from a running web UI:
//   node scripts/board-images.mjs http://localhost:5173 [board...]
// ImageMagick trims them and reduces them to a palette.
import { execFileSync } from "node:child_process";
import { mkdirSync, readdirSync } from "node:fs";
import { chromium } from "@playwright/test";

const out = new URL("../../assets/boards/", import.meta.url).pathname;
const [url, ...ids] = process.argv.slice(2);
if (!url) throw new Error("usage: board-images.mjs URL [board...]");
mkdirSync(out, { recursive: true });
const boards = ids.length ? ids : readdirSync(out).map((name) => name.replace(/\.png$/, ""));

const browser = await chromium.launch();
const page = await browser.newPage({
  viewport: { width: 1600, height: 1600 }, deviceScaleFactor: 1.5, colorScheme: "light",
});
for (const board of boards) {
  await page.goto(`${url}/?board=${board}`);
  await page.waitForSelector(".pico-board-svg-wrapper svg");
  // ImageMagick cannot trim the shadow under the board.
  await page.addStyleTag({ content: "* { filter: none !important }" });
  await page.evaluate(() => {
    const art = document.querySelector(".pico-board-svg-wrapper");
    const svg = art.querySelector("svg");
    const { width, height } = svg.viewBox.baseVal;
    const scale = 1000 / Math.max(width, height);
    const frame = document.createElement("div");
    frame.id = "board-image";
    // The label colours are inherited from the parent.
    frame.className = art.parentElement.className;
    frame.style.cssText = `position:fixed;inset:0 auto auto 0;z-index:9999;overflow:hidden;background:#fff;transform:none;padding:0;width:${width * scale}px;height:${height * scale}px`;
    // The inline style of the drawing also holds its colours.
    for (const element of [art, svg])
      Object.assign(element.style, { width: "100%", height: "100%", maxHeight: "none", transform: "none", overflow: "hidden" });
    frame.append(art);
    document.body.append(frame);
  });
  const file = `${out}${board}.png`;
  await page.locator("#board-image").screenshot({ path: file });
  execFileSync("magick", [file, "-shave", "6x6", "-fuzz", "3%", "-trim", "+repage", "-bordercolor", "white", "-border", "24",
    "-colors", "128", "-strip", `PNG8:${file}`]);
  console.log(file);
}
await browser.close();
