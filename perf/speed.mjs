// How fast mimop runs typical firmware, as virtual time per wall-clock time.
//
//   cargo build --release -p mimop-cli && web/bindings/build-wasm.sh
//   cargo run --profile profiling -p mimop-icount -- build-firmware --out /tmp/fw
//   node perf/speed.mjs /tmp/fw [only cases containing this text]
//
// The C2A case needs the firmware that scripts/c2a-devtools.sh builds. Cases without their firmware are skipped.
//
// "native" is `mimop run`, "browser" the same firmware in headless Chromium. Takes about two minutes on an idle machine.
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { cpus } from "node:os";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("..", import.meta.url));
const { chromium } = createRequire(`${root}web/`)("@playwright/test");
const pkg = `${root}web/bindings/pkg/`;
const target = process.env.CARGO_TARGET_DIR ?? `${root}target`;
const fw = process.argv[2];
const sample = (name) => `${root}web/public/firmware/${JSON.parse(readFileSync(`${root}web/public/firmware/manifest.json`)).samples.find((s) => s.id === name).file}`;

const CASES = [
  ["Blink, sleeping between toggles", "nucleo-f411re", sample("nucleo-blink")],
  ["Blink, sleeping between toggles", "nucleo-g071rb", sample("g071-blink")],
  ["Blink, busy-wait delay", "pico", sample("rp2040-blink")],
  ["Blink, busy-wait delay", "pico2", sample("rp2350-blink")],
  ["Blink, busy-wait delay", "arduino-uno", sample("uno-blink")],
  // The FreeRTOS test firmware goes idle after a few milliseconds, so it would only measure sleeping.
  ["FreeRTOS tasks at 10% CPU load", "pico2", `${fw}/rp2350/freertos_load.elf`],
  ["Ethernet, waiting for frames", "nucleo-h743zi2", sample("h743-eth-ping")],
  ["C2A flight software", "nucleo-h753zi", `${target}/c2a/thumbv7em-none-eabihf/release/monazite`],
  ["Zephyr shell, waiting for input", "pico", sample("zephyr-pico-shell")],
  ["Zephyr shell, waiting for input", "nucleo-h743zi2", sample("zephyr-nucleo-h743zi2-shell")],
  ["Zephyr dining philosophers", "pico", sample("zephyr-pico-philosophers")],
  ["Zephyr dining philosophers", "nucleo-f411re", sample("zephyr-nucleo-f411re-philosophers")],
  ["WS2812 LEDs over PIO and DMA", "pico", `${fw}/rp2040/dma_ws2812.elf`],
  ["WS2812 LEDs over PIO and DMA", "pico2", `${fw}/rp2350/dma_ws2812.elf`],
  ["UART echo by polling", "pico", sample("rp2040-uart-echo")],
  ["Computing on one core", "pico", `${fw}/rp2040/arith_loop.elf`],
  ["Computing on one core", "pico2", `${fw}/rp2350/arith_loop.elf`],
  ["Computing on Hazard3", "pico2", `${fw}/rp2350/h3_compute.elf`],
  ["Hazard3 TIMER delay", "pico2", `${fw}/rp2350/h3_poll.elf`],
  ["Hazard3 waiting for MTIME", "pico2", `${fw}/rp2350/h3_wfi.elf`],
  ["Computing on one core", "nucleo-f411re", `${fw}/stm32f411/busy_loop.elf`],
  ["Computing on one core", "nucleo-h743zi2", `${fw}/stm32h743/busy_loop.elf`],
  ["Computing on both cores", "pico", `${fw}/rp2040/dualcore_compute.elf`],
  ["Computing on both cores", "pico2", `${fw}/rp2350/dualcore_compute.elf`],
];

const median = (values) => values.sort((a, b) => a - b)[values.length >> 1];

function wall(board, elf, ticks) {
  const start = performance.now();
  const run = spawnSync(`${target}/release/mimop`, ["run", elf, "--board", board, "--timeout", `${ticks}tick`], { stdio: ["ignore", "ignore", "pipe"] });
  if (run.status) throw new Error(run.stderr.toString());
  return performance.now() - start;
}

/** Ticks per second, from two run lengths so that start-up cancels out. */
function native(board, elf) {
  let ticks = 1e7;
  while (wall(board, elf, ticks) < 400) ticks *= 4;
  const short = median([0, 1, 2].map(() => wall(board, elf, ticks / 4)));
  const long = median([0, 1, 2].map(() => wall(board, elf, ticks)));
  return (ticks * 0.75) / ((long - short) / 1000);
}

async function inBrowser([board, elf]) {
  const { default: init, EmulatorBridge } = await import("/mimop_wasm.js");
  await init();
  const emulator = new EmulatorBridge(board);
  emulator.load_elf(Uint8Array.from(atob(elf), (c) => c.charCodeAt(0)));
  const hz = emulator.sys_clk_hz();
  const run = (ms) => {
    const start = performance.now();
    const from = emulator.current_tick();
    while (performance.now() - start < ms) emulator.run_slice(Math.max(1000, hz / 500));
    return (emulator.current_tick() - from) / ((performance.now() - start) / 1000);
  };
  run(250);
  const rates = [run(300), run(300), run(300)].sort((a, b) => a - b);
  if (emulator.is_halted()) throw new Error(`halted: ${emulator.halt_reason()}`);
  return { hz: emulator.sys_clk_hz(), rate: rates[1] };
}

const server = createServer((request, response) => {
  if (request.url === "/") return response.setHeader("content-type", "text/html").end("<!doctype html>");
  const type = request.url.endsWith(".wasm") ? "application/wasm" : "text/javascript";
  try {
    response.setHeader("content-type", type).end(readFileSync(pkg + request.url.slice(1)));
  } catch {
    response.writeHead(404).end();
  }
}).listen(0, "127.0.0.1");
const browser = await chromium.launch();
const page = await browser.newPage();
await page.goto(`http://127.0.0.1:${server.address().port}/`);

const show = (speed) => speed >= 1000 ? ">1000x" : `${speed >= 10 ? Number(speed.toPrecision(2)) : speed.toFixed(1)}x`;
console.log(`${cpus()[0].model}, Chromium ${browser.version()}\n`);
console.log("| Board | Firmware | Native | Browser |\n|---|---|---|---|");
const only = process.argv[3];
for (const [name, board, elf] of CASES.filter(([name]) => !only || name.includes(only))) {
  if (!existsSync(elf)) {
    console.error(`skipped, no ${elf}`);
    continue;
  }
  const { hz, rate } = await page.evaluate(inBrowser, [board, readFileSync(elf).toString("base64")]);
  console.log(`| \`${board}\` (${hz / 1e6} MHz) | ${name} | ${show(native(board, elf) / hz)} | ${show(rate / hz)} |`);
}
await browser.close();
server.close();
