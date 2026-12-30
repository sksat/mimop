// Records a web page, driven with a visible mouse pointer: the web UI, or the F Prime ground system.
//
//   web/bindings/build-wasm.sh && (cd web && pnpm build:samples)
//   node scripts/gifs/browser.mjs overview    # assets/demo/overview.gif
//   node scripts/gifs/browser.mjs browser     # assets/demo/browser.gif, needs the optional DMA Pico sample
//   node scripts/gifs/browser.mjs fprime      # assets/demo/fprime.gif, needs MIMOP_ZEPHYR_PYTHON of scripts/fprime-gds.sh
//
// Needs ffmpeg and the Chromium of Playwright. PORT picks the port of the server, and
// SERVING=1 records one that already runs there.
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../..", import.meta.url));
const { chromium, expect } = createRequire(`${root}web/`)("@playwright/test");
const name = process.argv[2];
const output = `${root}assets/demo/${name}.gif`;
const port = process.env.PORT ?? "5299";
const size = { width: 1200, height: 720 };
const frames = mkdtempSync(join(tmpdir(), "mimop-gif-"));

const POINTER = `<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24">
<path d="M4 2v17l4.6-4.2 2.9 6.6 3-1.3-2.9-6.5H18z" fill="#111" stroke="#fff" stroke-width="1.5" stroke-linejoin="round"/></svg>`;

/** Headless Chromium draws no pointer, so the page gets one that follows the mouse. */
function addPointer(svg) {
  addEventListener("DOMContentLoaded", () => {
    const pointer = document.createElement("div");
    pointer.innerHTML = svg;
    pointer.style.cssText = "position:fixed;left:0;top:0;z-index:2147483647;pointer-events:none;translate:-40px -40px";
    // The popover top layer keeps it above open dialogs and menus.
    pointer.popover = "manual";
    pointer.style.cssText += ";margin:0;padding:0;border:0;background:none;overflow:visible";
    document.body.append(pointer);
    const raise = () => { pointer.hidePopover(); pointer.showPopover(); };
    raise();
    addEventListener("mousemove", (e) => { pointer.style.translate = `${e.clientX - 4}px ${e.clientY - 2}px`; }, true);
    addEventListener("mousedown", (e) => {
      const ring = document.createElement("div");
      ring.style.cssText = "position:absolute;left:-10px;top:-12px;width:28px;height:28px;border:3px solid #e8622c;border-radius:50%";
      pointer.append(ring);
      ring.animate([{ opacity: 1, scale: 0.4 }, { opacity: 0, scale: 1.4 }], 450).onfinish = () => ring.remove();
    }, true);
    addEventListener("click", () => setTimeout(raise, 50), true);
  });
}

let mouse = { x: 640, y: 600 };
async function moveTo(page, locator) {
  await locator.scrollIntoViewIfNeeded();
  const box = await locator.boundingBox();
  const to = { x: box.x + box.width / 2, y: box.y + box.height / 2 };
  const steps = Math.max(12, Math.round(Math.hypot(to.x - mouse.x, to.y - mouse.y) / 22));
  for (let i = 1; i <= steps; i++) {
    const t = i / steps, ease = t * t * (3 - 2 * t);
    await page.mouse.move(mouse.x + (to.x - mouse.x) * ease, mouse.y + (to.y - mouse.y) * ease);
    await page.waitForTimeout(14);
  }
  mouse = to;
}
async function click(page, locator) {
  await moveTo(page, locator);
  await page.waitForTimeout(250);
  await page.mouse.down();
  await page.waitForTimeout(80);
  await page.mouse.up();
}
async function type(page, text) {
  const pause = Math.min(70, 1800 / text.length);
  for (const key of text) { await page.keyboard.type(key); await page.waitForTimeout(pause); }
  await page.waitForTimeout(250);
  await page.keyboard.press("Enter");
}

/** Playback speed of the frames recorded from now on. */
let playback = 1;

async function overview(page) {
  const status = page.getByRole("status", { name: "Emulator state" });
  await page.waitForTimeout(1200);
  await click(page, page.getByRole("button", { name: "Run Blink" }));
  await expect(status).toHaveText("Running");
  await page.waitForTimeout(2600);

  await click(page, page.getByRole("button", { name: /^Board:/ }));
  await page.waitForTimeout(700);
  await click(page, page.getByRole("option", { name: /Nucleo-F411RE/ }).or(page.getByRole("button", { name: /^ST Nucleo-F411RE/ })).first());
  await page.waitForTimeout(1000);
  await click(page, page.getByRole("button", { name: /^Firmware/ }).first());
  await page.waitForTimeout(700);
  await click(page, page.getByRole("button", { name: /Zephyr shell/ }).first());
  await page.waitForTimeout(500);
  await click(page, page.getByRole("button", { name: "Run", exact: true }));
  await page.waitForTimeout(1200);
  await click(page, page.locator(".xterm-screen:visible").first());
  await type(page, "kernel version");
  await page.waitForTimeout(900);
  await type(page, "device list");
  await page.waitForTimeout(2500);
}

async function game(page) {
  await click(page, page.getByRole("button", { name: /^Firmware/ }).first());
  await page.waitForTimeout(600);
  await click(page, page.getByRole("button", { name: /DMA Pico game/ }).first());
  await page.waitForTimeout(1200);
  await click(page, page.getByRole("button", { name: "Run", exact: true }));
  const output = page.locator(".xterm-rows").first();
  playback = 8;
  await expect(output).toContainText("beat 1", { timeout: 60_000 });
  for (const label of ["A down", "A up"]) {
    await click(page, page.getByLabel(label));
    await page.waitForTimeout(6000);
  }
  await click(page, page.getByLabel("A press"));
  await expect(output).toContainText("start: ", { timeout: 60_000 });
  await page.waitForTimeout(12_000);
  for (let i = 0; i < 3; i++) {
    await click(page, page.getByLabel("A press"));
    await page.waitForTimeout(14_000);
  }
}

/** Sends commands from the ground system page to F Prime on the emulated board. */
async function fprime(page) {
  const tab = (name) => page.getByText(name, { exact: true }).first();
  const events = page.getByRole("row");
  const command = page.getByRole("textbox", { name: /^Command string/ });
  await page.waitForTimeout(800);
  await click(page, command);
  await page.keyboard.press("ControlOrMeta+a");
  await type(page, 'CdhCore.cmdDisp.CMD_NO_OP_STRING, "hello from the ground"');
  await expect(page.getByRole("heading", { name: /CMD_NO_OP_STRING/ })).toBeVisible();
  await page.waitForTimeout(900);
  await click(page, page.getByRole("button", { name: "Send Command" }));
  await page.waitForTimeout(1500);
  await click(page, tab("Events"));
  await expect(events.filter({ hasText: "CMD_NO_OP_STRING completed" })).toBeVisible();
  await page.waitForTimeout(3500);
  await click(page, tab("Channels"));
  await page.waitForTimeout(4000);
}

const webUi = {
  server: ["pnpm", ["exec", "vite", "--host", "127.0.0.1", "--port", port, "--strictPort"], `${root}web`],
  ready: (page) => page.getByRole("button", { name: "Run Blink" }),
};
const scenes = {
  overview: { ...webUi, play: overview },
  browser: { ...webUi, play: game },
  fprime: {
    server: ["scripts/fprime-gds.sh", ["pico2", "--skip-browser-open", "--gui-port", port], root],
    ready: (page) => page.getByText("Commanding").first(),
    play: fprime,
  },
};
const scene = scenes[name];
if (!scene) throw new Error(`usage: browser.mjs ${Object.keys(scenes).join("|")}`);

const [command, args, cwd] = scene.server;
// A process group of its own, so that stopping it reaches the children too.
const server = process.env.SERVING ? null : spawn(command, args, { cwd, stdio: "ignore", detached: true });
let browser;
try {
  const url = `http://127.0.0.1:${port}/`;
  for (let i = 0; ; i++) {
    if (await fetch(url).then((r) => r.ok, () => false)) break;
    if (i > 300 || (server && server.exitCode !== null)) throw new Error(`no dev server on port ${port}`);
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  browser = await chromium.launch();
  const page = await browser.newPage({ viewport: size, colorScheme: "light" });
  await page.addInitScript(addPointer, POINTER);
  await page.goto(url);
  await expect(scene.ready(page)).toBeVisible();
  await page.waitForTimeout(1000);

  const shots = [];
  const cdp = await page.context().newCDPSession(page);
  cdp.on("Page.screencastFrame", ({ data, metadata, sessionId }) => {
    const file = join(frames, `${String(shots.length).padStart(5, "0")}.png`);
    writeFileSync(file, Buffer.from(data, "base64"));
    shots.push({ file, at: metadata.timestamp, playback });
    cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {});
  });
  await cdp.send("Page.startScreencast", { format: "png", maxWidth: size.width, maxHeight: size.height });
  try {
    await scene.play(page);
  } catch (error) {
    await page.screenshot({ path: `${output}.failed.png` });
    throw error;
  }
  await cdp.send("Page.stopScreencast");

  const last = shots.length - 1;
  const list = shots.map(({ file, at, playback }, i) => `file '${file}'\nduration ${(i < last ? (shots[i + 1].at - at) / playback : 2.5).toFixed(4)}`);
  writeFileSync(join(frames, "list.txt"), [...list, `file '${shots[last].file}'`].join("\n"));
  const filter = "fps=12,scale=960:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=160:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle";
  const made = spawnSync("ffmpeg", ["-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i", join(frames, "list.txt"), "-vf", filter, output], { stdio: "inherit" });
  if (made.status !== 0) throw new Error("ffmpeg failed");
  console.log(`${output}: ${shots.length} frames, ${(statSync(output).size / 1e6).toFixed(1)} MB`);
} finally {
  await browser?.close();
  if (server?.exitCode === null) process.kill(-server.pid, "SIGINT");
  rmSync(frames, { recursive: true, force: true });
}
