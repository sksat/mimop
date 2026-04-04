import { readFileSync } from "fs";
import { fileURLToPath } from "url";
import { dirname, join, resolve } from "path";
import { createRequire } from "module";

const __dirname = dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);

// Load WASM module via Node.js target build
const { EmulatorBridge } = require(resolve(__dirname, "pkg-node", "essiun_wasm.js"));

// Load firmware
const elfPath = join(__dirname, "..", "..", "soc", "rp2040", "tests", "firmware", "blink_simple.elf");
const elfData = readFileSync(elfPath);

// Benchmark step_batch
const STEPS = 1_000_000;
const ITERATIONS = 5;

console.log(`Benchmarking WASM: ${STEPS} steps x ${ITERATIONS} iterations\n`);

const results = [];
for (let i = 0; i < ITERATIONS; i++) {
  const bridge = new EmulatorBridge("pico");
  bridge.load_elf(new Uint8Array(elfData));

  const start = performance.now();
  const actual = bridge.step_batch(STEPS);
  const elapsed = performance.now() - start;

  const stepsPerSec = (actual / elapsed) * 1000;
  const pctRealtime = (stepsPerSec / 125_000_000) * 100;
  results.push({ actual, elapsed, stepsPerSec, pctRealtime });

  console.log(
    `  Run ${i + 1}: ${actual} steps in ${elapsed.toFixed(1)}ms → ${(stepsPerSec / 1e6).toFixed(2)}M steps/sec (${pctRealtime.toFixed(1)}% of 125MHz)`
  );
  bridge.free();
}

const avgStepsPerSec = results.reduce((a, r) => a + r.stepsPerSec, 0) / results.length;
const avgPct = (avgStepsPerSec / 125_000_000) * 100;
console.log(`\nAverage: ${(avgStepsPerSec / 1e6).toFixed(2)}M steps/sec (${avgPct.toFixed(1)}% of 125MHz realtime)`);
