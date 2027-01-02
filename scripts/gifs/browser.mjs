// Records a web page, driven with a visible mouse pointer: the web UI, the F Prime ground system or C2A DevTools.
//
//   web/bindings/build-wasm.sh && (cd web && pnpm build:samples)
//   node scripts/gifs/browser.mjs overview    # assets/demo/overview.gif, needs the DMA Pico sample
//   node scripts/gifs/browser.mjs browser     # assets/demo/browser.gif, needs the DMA Pico sample
//   node scripts/gifs/browser.mjs boards      # assets/demo/boards.gif, needs the samples of examples/
//   PORT=8900 node scripts/gifs/browser.mjs c2a  # assets/demo/c2a.gif, needs the tools of scripts/c2a-devtools.sh
//   node scripts/gifs/browser.mjs fprime      # assets/demo/fprime.gif, needs MIMOP_ZEPHYR_PYTHON of scripts/fprime-gds.sh
//
// Needs ffmpeg and the Chromium of Playwright. PORT picks the port of the server, and
// SERVING=1 records one that already runs there. BESIDE is then the address of the page
// that a scene shows on the right.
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

async function overview(page) {
  await startGame(page);
  await jump(page, 3);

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
  await type(page, "device list");
  await page.waitForTimeout(2500);
}

async function game(page) {
  await startGame(page, ["A down", "A up"]);
  await jump(page, 5);
}

/** Opens the game console, moves through its menu and starts the first game. */
async function startGame(page, moves = []) {
  await click(page, page.locator("#project-select"));
  await page.waitForTimeout(700);
  await click(page, page.locator("[data-sample-id=dma-cpu-gamepico]"));
  await page.waitForTimeout(1200);
  await click(page, page.getByRole("button", { name: "Run", exact: true }));
  const output = page.locator(".xterm-rows").first();
  await expect(output).toContainText("beat 1", { timeout: 60_000 });
  for (const label of moves) {
    await click(page, page.getByLabel(label));
    await page.waitForTimeout(700);
  }
  await click(page, page.getByLabel("A press"));
  await expect(output).toContainText("start: ", { timeout: 60_000 });
  await page.waitForTimeout(1500);
}

async function jump(page, times) {
  for (let i = 0; i < times; i++) {
    await click(page, page.getByLabel("A press"));
    await page.waitForTimeout(1100);
  }
}

/** Runs the two projects in which boards talk to each other. */
async function boards(page) {
  for (const [id, boards, answer] of [["uart-ping-pong", 2, "pong 008"], ["ethernet-ping-pong", 2, "reply: pong 9"]]) {
    await click(page, page.locator("#project-select"));
    await page.waitForTimeout(900);
    await click(page, page.locator(`[data-sample-id=${id}]`));
    await expect(page.locator("[data-member]")).toHaveCount(boards);
    await page.waitForTimeout(1500);
    await click(page, page.getByRole("button", { name: "Run", exact: true }));
    await expect(page.locator(".xterm-rows").first()).toContainText(answer, { timeout: 60_000 });
    await page.waitForTimeout(800);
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
  await page.waitForTimeout(2500);
  await click(page, tab("Evn"));
  await expect(events.filter({ hasText: "CMD_NO_OP_STRING completed" })).toBeVisible();
  await page.waitForTimeout(3500);
  await click(page, tab("Chn"));
  await page.waitForTimeout(4000);
}

const webUi = {
  server: ["pnpm", ["exec", "vite", "--host", "127.0.0.1", "--port", port, "--strictPort"], `${root}web`],
  ready: (page) => page.getByRole("button", { name: "Projects", exact: true }),
};
/** Sends commands from C2A DevTools to C2A on the emulated board and opens the telemetry. */
async function c2a(page) {
  await page.waitForTimeout(800);
  await click(page, page.getByText("Command", { exact: true }));
  const editor = page.locator(".monaco-editor").first();
  await expect(editor).toBeVisible();
  await page.waitForTimeout(700);
  await click(page, editor);
  for (const [i, command] of ["MOBC_RT.MOBC.NOP", "MOBC_RT.MOBC.TG_GENERATE_RT_TLM 0xf0"].entries()) {
    if (i) await page.keyboard.press("Enter");
    for (const key of command) { await page.keyboard.type(key); await page.waitForTimeout(45); }
    await page.waitForTimeout(500);
    // Shift+Enter sends the line.
    await page.keyboard.press("Shift+Enter");
    await page.waitForTimeout(2500);
  }
  await click(page, page.getByText("RT.MOBC.HK", { exact: true }));
  await expect(page.getByText("GS_CMD", { exact: true })).toBeVisible();
  await page.waitForTimeout(4000);
}

const scenes = {
  overview: { ...webUi, play: overview },
  browser: { ...webUi, play: game },
  boards: { ...webUi, play: boards },
  fprime: {
    server: ["scripts/fprime-gds.sh", ["pico2", "--web", "--skip-browser-open", "--gui-port", port], root],
    ready: (page) => page.getByRole("textbox", { name: /^Command string/ }),
    play: fprime,
    title: "F Prime GDS",
    size: { width: 760, height: 780 },
    beside: {
      title: "mimop",
      size: { width: 1040, height: 780 },
      async prepare(page) {
        await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
        await page.getByRole("button", { name: "Hex", exact: true }).click();
      },
    },
  },
  c2a: {
    server: ["scripts/c2a-devtools.sh", ["--web"], root],
    ready: (page) => page.getByText("RT.MOBC.HK", { exact: true }),
    play: c2a,
    title: "C2A DevTools",
    size: { width: 760, height: 780 },
    beside: {
      title: "mimop",
      size: { width: 1040, height: 780 },
      async prepare(page) {
        await expect(page.getByRole("status", { name: "Emulator state" })).toHaveText("Running");
        await page.getByRole("tab", { name: /^RTT/ }).or(page.getByRole("button", { name: /^RTT/ })).first().click();
        await expect(page.locator(".xterm-rows:visible").first()).toContainText("CYCLE", { timeout: 60_000 });
      },
    },
  },
};
const scene = scenes[name];
if (!scene) throw new Error(`usage: browser.mjs ${Object.keys(scenes).join("|")}`);

/** Records the frames of a page as they change. */
async function record(page, size, name) {
  const shots = [];
  const cdp = await page.context().newCDPSession(page);
  cdp.on("Page.screencastFrame", ({ data, metadata, sessionId }) => {
    const file = join(frames, `${name}${String(shots.length).padStart(5, "0")}.png`);
    writeFileSync(file, Buffer.from(data, "base64"));
    shots.push({ file, at: metadata.timestamp });
    cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {});
  });
  // The GIF has 12 frames a second. Capturing all 60 would slow the page down.
  await cdp.send("Page.startScreencast", { format: "png", maxWidth: size.width, maxHeight: size.height, everyNthFrame: 4 });
  return {
    shots,
    stop: () => cdp.send("Page.stopScreencast"),
    /** The input of ffmpeg from the time `start` to `end`. */
    list(start, end) {
      const lines = shots.map(({ file, at }, i) => {
        const from = i ? at : start, to = shots[i + 1]?.at ?? end;
        return `file '${file}'\nduration ${(to - from).toFixed(4)}`;
      });
      const path = join(frames, `${name}.txt`);
      writeFileSync(path, [...lines, `file '${shots.at(-1).file}'`].join("\n"));
      return ["-f", "concat", "-safe", "0", "-i", path];
    },
  };
}

const [command, args, cwd] = scene.server;
// A process group of its own, so that stopping it reaches the children too.
const server = process.env.SERVING ? null : spawn(command, args, { cwd, stdio: ["ignore", "ignore", "pipe"], detached: true });
let log = "";
server?.stderr.on("data", (data) => { log += data; });
let browser;
try {
  const url = `http://127.0.0.1:${port}/`;
  for (let i = 0; ; i++) {
    if (await fetch(url).then((r) => r.ok, () => false)) break;
    if (i > 300 || (server && server.exitCode !== null)) throw new Error(`no server on port ${port}\n${log}`);
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  browser = await chromium.launch();
  const open = async (url, viewport, pointer) => {
    const page = await browser.newPage({ viewport, colorScheme: "light" });
    if (pointer) await page.addInitScript(addPointer, POINTER);
    await page.goto(url);
    return page;
  };
  const main = scene.size ?? size;
  const page = await open(url, main, true);
  await expect(scene.ready(page)).toBeVisible();
  const { beside } = scene;
  let right;
  if (beside) {
    right = await open(process.env.BESIDE ?? log.match(/^Open (\S+)/m)[1], beside.size, false);
    await beside.prepare(right);
    await page.bringToFront();
  }
  await page.waitForTimeout(1000);

  const left = await record(page, main, "left");
  const other = right && await record(right, beside.size, "right");
  try {
    await scene.play(page);
  } catch (error) {
    await page.screenshot({ path: `${output}.failed.png` });
    throw error;
  }
  await left.stop();
  await other?.stop();

  const all = [left, ...(other ? [other] : [])];
  const start = Math.min(...all.map(({ shots }) => shots[0].at));
  // Hold the last frame before the GIF starts again.
  const end = Math.max(...all.map(({ shots }) => shots.at(-1).at)) + 2.5;
  const colors = "split[a][b];[a]palettegen=max_colors=160:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle";
  const titled = (title) => `fps=12,pad=iw:ih+36:0:36:0x2b3345,drawtext=text='${title}':x=14:y=9:fontsize=20:fontcolor=white`;
  const filter = beside
    ? `[0]${titled(scene.title)},pad=iw+10:ih:0:0:0xd5dae3[l];[1]${titled(beside.title)}[r];[l][r]hstack=shortest=1,scale=1400:-1:flags=lanczos,${colors}`
    : `fps=12,scale=960:-1:flags=lanczos,${colors}`;
  const inputs = all.flatMap(({ list }) => list(start, end));
  const made = spawnSync("ffmpeg", ["-loglevel", "error", "-y", ...inputs, "-filter_complex", filter, output], { stdio: "inherit" });
  if (made.status !== 0) throw new Error("ffmpeg failed");
  console.log(`${output}: ${left.shots.length} frames, ${(statSync(output).size / 1e6).toFixed(1)} MB`);
} finally {
  await browser?.close();
  if (server?.exitCode === null) process.kill(-server.pid, "SIGINT");
  rmSync(frames, { recursive: true, force: true });
}
