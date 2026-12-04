import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const root = resolve(import.meta.dirname, '../..');
const fixture = join(root, 'cli/tests/fixtures/scenario');
const examples = join(root, 'examples/scenarios');
const temp = mkdtempSync(join(tmpdir(), 'essiun-scenario-equivalence-'));
const wasm = require('../bindings/pkg-scenario-node/essiun_wasm_scenario.js');
const cases = [
  ['s1', 's1_ready_press.ts', 'pico', '42', undefined],
  ['s1', 's1_ready_press.ts', 'pico', '9007199254740993', 0],
  ['s2', 's2_debounce.ts', 'pico', '7', undefined],
  ['s3', 's3_adc_uart.ts', 'pico', '9', undefined],
  ['s6', 's6_mirror_monitor.ts', 'pico', '11', undefined],
  ['uno', 'uno_button_led.ts', 'arduino-uno', '5', undefined],
  ['generic', { name: 'pico2 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'pico2', '42', undefined],
  ['generic', { name: 'xiao-rp2040 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'xiao-rp2040', '42', undefined],
  ['generic', { name: 'xiao-rp2350 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'xiao-rp2350', '42', undefined],
  // Failure paths carry source sites, pending waits and UART tails, which are
  // where a wasm-only divergence (stack format, source map) would show.
  ['s1', { name: 'timeout', source: 'import type { Scenario } from "essiun-scenario";\nexport default async function (s: Scenario<"pico">) {\n  await s.wait(s.uart(0).line("ready"), { within: "1s" });\n  await s.wait(s.gpio(25).rise(), { within: "10us" });\n}\n' }, 'pico', '3', undefined],
  ['s1', { name: 'rejection', source: 'export default async function (s) {\n  s.spawn(async () => { await s.sleep("2ms"); throw new Error("boom"); });\n  await s.sleep("5ms");\n}\n' }, 'pico', '0', undefined],
  ['s6', { name: 'monitor', source: 'export default async function (s) {\n  s.monitor.never(s.gpio(4).rise(), "no echo");\n  s.gpio(3).set(true);\n  await s.sleep("5ms");\n}\n' }, 'pico', '0', undefined],
  ['s1', { name: 'recursion', source: 'export default async function(s) { function f(n){ return f(n+1)+1; } f(0); }' }, 'pico', '0', undefined],
  ['s1', { name: 'spawned recursion', source: 'export default async function(s) { s.spawn(async () => { function f(n){ return f(n+1)+1; } f(0); }); await s.sleep("1ms"); }' }, 'pico', '0', undefined],
  ['s1', { name: 'Math software intrinsics', source: `export default async function(s) {
    const unary = ['sin','cos','tan','asin','acos','atan','sinh','cosh','tanh','asinh','acosh','atanh','exp','expm1','log','log1p','log10','log2','cbrt'];
    for (let i = 0; i < 400; i++) {
      const x = (i - 200) / 37;
      s.log(unary.map(name => name + ':' + Math[name](x)).join(','), Math.atan2(x, x + 0.25), Math.hypot(x, x + 0.25, x - 0.5), Math.pow(x, 1.5));
    }
  }` }, 'pico', '0', undefined],
];

function command(bin, args, cwd = root) {
  return spawnSync(bin, args, { cwd, encoding: 'utf8', env: {
    ...process.env, CARGO_BUILD_RUSTC_WRAPPER: '', RUSTC_WRAPPER: '',
    CARGO_NET_OFFLINE: 'true', CARGO_TARGET_DIR: join(root, 'target'),
  } });
}
function checked(bin, args) {
  const result = command(bin, args);
  if (result.status !== 0) throw new Error(`${bin} ${args.join(' ')}: ${result.error ?? result.stderr}`);
}
function available(bin) {
  return command(bin, ['--version']).status === 0;
}
function firmware(name) {
  const elf = join(temp, `${name}.elf`);
  if (name === 'uno') {
    if (!available('clang') || !available('avr-ld')) return null;
    const probe = spawnSync('clang', ['--target=avr', '-mmcu=atmega328p', '-x', 'assembler', '-c', '-', '-o', '/dev/null'], { stdio: ['ignore', 'pipe', 'pipe'], encoding: 'utf8' });
    if (probe.status !== 0) return null;
    checked('clang', ['--target=avr', '-mmcu=atmega328p', '-nostdlib', '-Wl,-e,__start', join(fixture, 'uno.S'), '-o', elf]);
  } else {
    if (['arm-none-eabi-gcc', 'arm-none-eabi-as', 'arm-none-eabi-ld'].some((tool) => !available(tool))) return null;
    const obj = join(temp, `${name}.o`);
    const startup = join(temp, 'startup.o');
    const source = name === 'generic' ? join(temp, 'generic.c') : join(fixture, `${name}.c`);
    if (name === 'generic') writeFileSync(source, 'void reset_handler(void) { for (;;) { __asm__ volatile ("nop"); } }\n');
    checked('arm-none-eabi-gcc', ['-mcpu=cortex-m0plus', '-mthumb', '-nostdlib', '-ffreestanding', '-Os', '-c', source, '-o', obj]);
    checked('arm-none-eabi-as', ['-mcpu=cortex-m0plus', '-mthumb', join(fixture, '_startup.s'), '-o', startup]);
    checked('arm-none-eabi-ld', ['-T', join(root, 'soc/rp2040/tests/firmware/minimal.ld'), startup, obj, '-o', elf]);
  }
  return elf;
}
function cli(args) {
  if (process.env.ESSIUN_BIN) return command(process.env.ESSIUN_BIN, args, temp);
  return command('cargo', ['run', '-q', '-j', '4', '--manifest-path', join(root, 'Cargo.toml'), '-p', 'essiun', '--release', '--', ...args], temp);
}
function report(elf, board, seed, limit, source) {
  const path = join(temp, 'scenario.ts');
  const output = join(temp, 'report.json');
  writeFileSync(path, source);
  const args = ['run', elf, '--board', board, '--scenario', 'scenario.ts', '--seed', seed, '--scenario-report', output];
  if (limit !== undefined) args.push('--timeout', String(limit));
  const result = cli(args);
  if (![0, 1].includes(result.status)) throw new Error(`CLI failed: ${result.error ?? result.stderr}`);
  return { outcome: JSON.parse(readFileSync(output, 'utf8')), uart: result.stdout };
}
function compare(label, expected, actual) {
  try { assert.deepStrictEqual(actual, expected); }
  catch (error) { console.error(`Mismatch: ${label}\n${error.message}`); throw error; }
}
let ran = 0;
const built = new Map();
function webRun(elf, board, source, seed, limit, budgets) {
  const bridge = new wasm.EmulatorBridge(board);
  bridge.load_elf(readFileSync(elf));
  let result = JSON.parse(bridge.scenario_start(source, seed, limit));
  let uart = bridge.drain_uart_tx_string(0);
  let step = 0;
  while (result.status === 'running') {
    result = JSON.parse(bridge.scenario_resume(budgets(step++)));
    uart += bridge.drain_uart_tx_string(0);
  }
  uart += bridge.drain_uart_tx_string(0);
  return { result, uart };
}
for (const [firmwareName, scenarioName, board, seed, limit] of cases) {
  if (!built.has(firmwareName)) built.set(firmwareName, firmware(firmwareName));
  const elf = built.get(firmwareName);
  if (!elf) {
    const reason = `${typeof scenarioName === 'string' ? scenarioName : scenarioName.name}: ${firmwareName === 'uno' ? 'AVR' : 'ARM'} toolchain unavailable`;
    if (process.env.ESSIUN_REQUIRE_FIRMWARE === '1') throw new Error(`SKIP ${reason}`);
    console.log(`SKIP ${reason}`);
    continue;
  }
  const source = typeof scenarioName === 'string' ? readFileSync(join(examples, scenarioName), 'utf8') : scenarioName.source;
  const label = typeof scenarioName === 'string' ? scenarioName : scenarioName.name;
  const expected = report(elf, board, seed, limit, source);
  let random = 0x9e3779b9;
  for (const [schedule, budgets] of [
    ['fixed', (step) => [1, 997, 1e12][Math.min(step, 2)]],
    ['seeded', () => { random ^= random << 13; random ^= random >>> 17; random ^= random << 5; return 1 + (random >>> 0) % 1_000_000; }],
  ]) {
    const actual = webRun(elf, board, source, seed, limit, budgets);
    assert.equal(actual.result.status, 'done', `${label} ${schedule}`);
    compare(`${label} ${schedule} outcome`, expected.outcome, actual.result.outcome);
    compare(`${label} ${schedule} UART0`, expected.uart, actual.uart);
  }
  console.log(`PASS ${label} (${expected.outcome.passed ? 'passed' : `${expected.outcome.failure?.kind} at ${JSON.stringify(expected.outcome.failure?.site ?? null)}`})`);
  ran++;
}
if (ran === 0) throw new Error('No firmware toolchain available; equivalence did not run');

const invalid = [
  'enum X { A }',
  'namespace N { export const x = 1 }',
  '@sealed class X {}',
  'const x = <div/>;',
  'export default async function(s) { await import("x"); }',
  'import { x } from "x"; export default x;',
  'export default 1; export default 2;',
  'export default function( {',
];
const diagnosticElf = built.get('s1');
if (diagnosticElf) {
  for (const source of invalid) {
    const path = join(temp, 'scenario.ts');
    writeFileSync(path, source);
    const result = cli(['run', diagnosticElf, '--board', 'pico', '--scenario', 'scenario.ts']);
    assert.equal(result.status, 2, result.stderr);
    const cliDiagnostics = result.stderr.trim().split('\n').filter((line) => line.includes('scenario.ts:')).map((line) => {
      const match = /scenario\.ts:(\d+):(\d+): (.*)$/.exec(line);
      if (!match) throw new Error(`Unexpected diagnostic: ${line}`);
      return { line: Number(match[1]), column: Number(match[2]), message: match[3] };
    });
    const compiled = JSON.parse(wasm.EmulatorBridge.scenario_compile(source));
    assert.equal(compiled.ok, false);
    compare(`diagnostics for ${source}`, cliDiagnostics, compiled.diagnostics);
  }
  console.log(`PASS ${invalid.length} rejected TypeScript snippets`);
}
console.log(`Scenario equivalence: ${ran} firmware cases passed`);
