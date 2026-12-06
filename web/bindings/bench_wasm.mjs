import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";
import { createRequire } from "node:module";

const here = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const { EmulatorBridge } = require(resolve(here, "pkg-node", "essiun_wasm.js"));
const [board = "pico", firmware = resolve(here, "../../soc/rp2040/tests/firmware/blink_simple.elf"), budgetArg] = process.argv.slice(2);
const budget = budgetArg === undefined ? 1_000_000 : Number(budgetArg);
if (!Number.isSafeInteger(budget) || budget <= 0) {
  throw Error("tick budget must be a positive safe integer");
}
const elf = readFileSync(resolve(firmware));
const runs = [];
for (let run = 0; run < 5; run++) {
  const bridge = new EmulatorBridge(board);
  bridge.load_elf(new Uint8Array(elf));
  const start = performance.now();
  if (budgetArg === undefined) {
    bridge.step_batch(budget);
  } else {
    for (let done = 0; done < budget; done += 4_000_000) {
      bridge.run_slice(Math.min(4_000_000, budget - done));
    }
  }
  const seconds = (performance.now() - start) / 1000;
  const ticks = bridge.current_tick();
  const rate = ticks / seconds;
  runs.push(rate);
  console.log(`Run ${run + 1}: ${ticks} ticks in ${seconds.toFixed(3)} s; ${(rate / 1e6).toFixed(2)}M ticks/s`);
  bridge.free();
}
if (budgetArg === undefined) {
  const average = runs.reduce((sum, rate) => sum + rate, 0) / runs.length;
  console.log(`Average: ${(average / 1e6).toFixed(2)}M steps/s (${(average / 125_000_000 * 100).toFixed(1)}% of 125MHz realtime)`);
} else {
  runs.sort((a, b) => a - b);
  console.log(`Median: ${(runs[2] / 1e6).toFixed(2)}M ticks/s`);
}
