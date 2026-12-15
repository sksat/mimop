import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import { createRequire } from "node:module";

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const { EmulatorBridge } = require(resolve(here, "pkg-node", "essiun_wasm.js"));
// usage: node bench_wasm.mjs [board] [elf] [ticks] [warmup runs = 1] [ticks per run_slice = 4000000]
const [board = "pico", firmware = resolve(here, "../../soc/rp2040/tests/firmware/blink_simple.elf"), budgetArg, warmupArg = "1", sliceArg = "4000000"] = process.argv.slice(2);
const budget = budgetArg === undefined ? 1_000_000 : Number(budgetArg);
// Discarded runs let V8 tier the hot loop up first; a short workload such as
// the FreeRTOS boot otherwise measures mostly Liftoff code.
const warmup = Number(warmupArg);
const slice = Number(sliceArg);
if (!Number.isSafeInteger(budget) || budget <= 0) {
  throw Error("tick budget must be a positive safe integer");
}
if (!Number.isSafeInteger(warmup) || warmup < 0 || !Number.isSafeInteger(slice) || slice <= 0) {
  throw Error("warmup must be a non-negative and slice a positive safe integer");
}
const elf = readFileSync(resolve(firmware));
const runs = [];
for (let run = -warmup; run < 5; run++) {
  const bridge = new EmulatorBridge(board);
  bridge.load_elf(new Uint8Array(elf));
  const start = performance.now();
  if (budgetArg === undefined) {
    bridge.step_batch(budget);
  } else {
    for (let done = 0; done < budget; done += slice) {
      bridge.run_slice(Math.min(slice, budget - done));
    }
  }
  const seconds = (performance.now() - start) / 1000;
  const ticks = bridge.current_tick();
  const rate = ticks / seconds;
  bridge.free();
  if (run < 0) {
    continue;
  }
  runs.push(rate);
  console.log(`Run ${run + 1}: ${ticks} ticks in ${seconds.toFixed(3)} s; ${(rate / 1e6).toFixed(2)}M ticks/s`);
}
if (budgetArg === undefined) {
  const average = runs.reduce((sum, rate) => sum + rate, 0) / runs.length;
  console.log(`Average: ${(average / 1e6).toFixed(2)}M steps/s (${(average / 125_000_000 * 100).toFixed(1)}% of 125MHz realtime)`);
} else {
  runs.sort((a, b) => a - b);
  console.log(`Median: ${(runs[2] / 1e6).toFixed(2)}M ticks/s`);
}
