import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const root = resolve(import.meta.dirname, '../..');
const fixture = join(root, 'cli/tests/fixtures/scenario');
const examples = join(root, 'examples/scenarios');
const temp = mkdtempSync(join(tmpdir(), 'mimop-scenario-equivalence-'));
const wasm = require('../bindings/pkg-scenario-node/mimop_wasm_scenario.js');
const { toInputScriptToml, toScenarioTs } = await import('../src/recording/export.ts');
const { decodeFrames } = await import('../src/ethernet/frames.ts');
const { pcap } = await import('../src/ethernet/pcap.ts');
const cases = [
  ['eth_ping', 'nucleo_eth_udp.ts', 'nucleo-h743zi2', '1'],
  ['eth_ping', 'nucleo_eth_udp.ts', 'nucleo-h753zi', '1'],
  ['udp_echo', 'nucleo_embassy_udp.ts', 'nucleo-h743zi2', '1'],
  ['udp_echo', 'nucleo_embassy_udp.ts', 'nucleo-h753zi', '1'],
  ['eth_ping', { name: 'frame timeout', source: `export default async function(s) {
    s.ethernet.plug();
    const frame = s.ethernet.frame();
    for (let within of ["103ms", "10us"]) {
      const { data } = await s.wait(frame, { within });
      s.log(Array.from(data, b => b.toString(16).padStart(2, "0")).join(""));
    }
  }` }, 'nucleo-h743zi2', '1'],
  ['eth_ping', { name: 'unplugged send', source: `export default async function(s) {
    s.ethernet.send(new Uint8Array(60));
  }` }, 'nucleo-h743zi2', '1'],
  ['eth_ping', { name: 'before link-up', source: `export default async function(s) {
    s.ethernet.plug();
    s.ethernet.send(new Uint8Array(60));
    await s.sleep("10us");
  }` }, 'nucleo-h743zi2', '1'],
  ['s1', 's1_ready_press.ts', 'pico', '42', undefined],
  ['s1', 's1_ready_press.ts', 'pico', '9007199254740993', 0],
  ['s2', 's2_debounce.ts', 'pico', '7', undefined],
  ['s3', 's3_adc_uart.ts', 'pico', '9', undefined],
  ['s6', 's6_mirror_monitor.ts', 'pico', '11', undefined],
  ['s7', 'fault_watchdog.ts', 'pico', '17', undefined],
  ['uno', 'uno_button_led.ts', 'arduino-uno', '5', undefined],
  ['irq_demo', 'nucleo_irq_echo_b1.ts', 'nucleo-f411re', '13', undefined],
  ['generic', { name: 'pico2 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'pico2', '42', undefined],
  ['generic', { name: 'xiao-rp2040 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'xiao-rp2040', '42', undefined],
  ['generic', { name: 'xiao-rp2350 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'xiao-rp2350', '42', undefined],
  ['irq_demo', { name: 'nucleo-f411re sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-f411re', '42', undefined],
  ['f446_irq', { name: 'nucleo-f446re sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-f446re', '42', undefined],
  ['l476_hello', { name: 'nucleo-l476rg sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-l476rg', '42', undefined],
  ['g071_hello', { name: 'nucleo-g071rb sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-g071rb', '42', undefined],
  ['h743_hello', { name: 'nucleo-h743zi2 sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-h743zi2', '42', undefined],
  ['h743_hello', { name: 'nucleo-h753zi sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'nucleo-h753zi', '42', undefined],
  ['f103_hello', { name: 'blue-pill sleep', source: 'export default async function(s) { await s.sleep("1us"); }' }, 'blue-pill', '42', undefined],
  // Failure paths carry source sites, pending waits and UART tails, which are
  // where a wasm-only divergence (stack format, source map) would show.
  ['s1', { name: 'timeout', source: 'import type { Scenario } from "mimop-scenario";\nexport default async function (s: Scenario<"pico">) {\n  await s.wait(s.uart(0).line("ready"), { within: "1s" });\n  await s.wait(s.gpio(25).rise(), { within: "10us" });\n}\n' }, 'pico', '3', undefined],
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
function checked(bin, args, cwd) {
  const result = command(bin, args, cwd);
  if (result.status !== 0) throw new Error(`${bin} ${args.join(' ')}: ${result.error ?? result.stderr}`);
}
function available(bin) {
  return command(bin, ['--version']).status === 0;
}
const stm32Firmware = new Map([
  ['irq_demo', ['nucleo-f411re', 'irq_demo.s', 'f411.ld', 'cortex-m4']],
  ['f446_irq', ['nucleo-f446re', 'irq_demo.s', 'f446.ld', 'cortex-m4']],
  ['l476_hello', ['nucleo-l476rg', 'hello.s', 'l476.ld', 'cortex-m4']],
  ['g071_hello', ['nucleo-g071rb', 'hello.s', 'g071.ld', 'cortex-m0plus']],
  ['h743_hello', ['nucleo-h743zi2', 'hello.s', 'h743.ld', 'cortex-m7']],
  ['f103_hello', ['blue-pill', 'hello.s', 'f103.ld', 'cortex-m3']],
]);

function firmware(name) {
  const elf = join(temp, `${name}.elf`);
  if (name === 'uno') {
    if (!available('clang') || !available('avr-ld')) return null;
    const probe = spawnSync('clang', ['--target=avr', '-mmcu=atmega328p', '-x', 'assembler', '-c', '-', '-o', '/dev/null'], { stdio: ['ignore', 'pipe', 'pipe'], encoding: 'utf8' });
    if (probe.status !== 0) return null;
    checked('clang', ['--target=avr', '-mmcu=atmega328p', '-nostdlib', '-Wl,-e,__start', join(fixture, 'uno.S'), '-o', elf]);
  } else if (name === 'udp_echo') {
    const dir = join(root, 'board/nucleo-h743zi2/tests/firmware-embassy-eth');
    const target = 'thumbv7em-none-eabihf';
    const libs = command('rustc', ['--print', 'target-libdir', '--target', target], dir);
    if (libs.status !== 0 || !existsSync(libs.stdout.trim())) return null;
    checked('cargo', ['build', '-j', '4', '--release', '--locked', '--target-dir', 'target', '--bin', name], dir);
    return join(dir, 'target', target, 'release', name);
  } else if (name === 'eth_ping') {
    if (!available('arm-none-eabi-gcc')) return null;
    const dir = join(root, 'board/nucleo-h743zi2/tests/firmware');
    checked('arm-none-eabi-gcc', ['-mcpu=cortex-m7', '-mthumb', '-nostdlib', '-ffreestanding', '-Os',
      '-Wl,--build-id=none', '-T', join(dir, 'h743.ld'), join(dir, 'eth_ping.c'), '-o', elf]);
  } else if (stm32Firmware.has(name)) {
    if (['arm-none-eabi-as', 'arm-none-eabi-ld'].some((tool) => !available(tool))) return null;
    const obj = join(temp, `${name}.o`);
    const [board, source, script, cpu] = stm32Firmware.get(name);
    const dir = join(root, 'board', board, 'tests/firmware');
    checked('arm-none-eabi-as', [`-mcpu=${cpu}`, '-mthumb', '-I', dir, join(dir, source), '-o', obj]);
    checked('arm-none-eabi-ld', ['-T', join(dir, script), obj, '-o', elf]);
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
  if (process.env.MIMOP_BIN) return command(process.env.MIMOP_BIN, args, temp);
  return command('cargo', ['run', '-q', '-j', '3', '--manifest-path', join(root, 'Cargo.toml'), '-p', 'mimop-cli', '--release', '--', ...args], temp);
}
function report(elf, board, seed, limit, source, verbose = false) {
  const path = join(temp, 'scenario.ts');
  const output = join(temp, 'report.json');
  writeFileSync(path, source);
  const args = ['run', elf, '--board', board, '--scenario', 'scenario.ts', '--seed', seed, '--scenario-report', output];
  if (limit !== undefined) args.push('--timeout', `${limit}tick`);
  const capture = (elf === built.get('eth_ping') || elf === built.get('udp_echo')) ? join(temp, 'scenario.pcap') : undefined;
  if (capture) args.push('--pcap', capture);
  if (verbose) args.push('--verbose');
  const result = cli(args);
  if (![0, 1].includes(result.status)) throw new Error(`CLI failed: ${result.error ?? result.stderr}`);
  return { capture: capture && readFileSync(capture), outcome: JSON.parse(readFileSync(output, 'utf8')), uart: result.stdout, gpio: verbose ? cliGpio(result.stderr) : undefined };
}
function cliGpio(stderr) {
  const match = stderr.match(/GPIO:\s*out=0x([0-9a-f]+)\s+oe=0x([0-9a-f]+)/i);
  assert.ok(match, `CLI GPIO summary missing: ${stderr}`);
  const [out, oe] = match.slice(1).map((hex) => BigInt(`0x${hex}`));
  const word = (bits, shift) => Number((bits >> shift) & 0xffff_ffffn);
  return { outputLo: word(out, 0n), outputHi: word(out, 32n), outputEnableLo: word(oe, 0n), outputEnableHi: word(oe, 32n) };
}
// Ports beyond the first 64 pins are not part of the CLI summary.
function summaryGpio({ outputLo, outputHi = 0, outputEnableLo, outputEnableHi = 0 }) {
  return { outputLo: outputLo >>> 0, outputHi: outputHi >>> 0, outputEnableLo: outputEnableLo >>> 0, outputEnableHi: outputEnableHi >>> 0 };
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
  const frames = decodeFrames(bridge.drain_ethernet_frames());
  let uart = bridge.drain_uart_tx_string(0);
  let step = 0;
  while (result.status === 'running') {
    result = JSON.parse(bridge.scenario_resume(budgets(step++)));
    uart += bridge.drain_uart_tx_string(0);
    frames.push(...decodeFrames(bridge.drain_ethernet_frames()));
  }
  uart += bridge.drain_uart_tx_string(0);
  return { result, frames, uart, gpio: JSON.parse(bridge.gpio_snapshot_json()) };
}
for (const [firmwareName, scenarioName, board, seed, limit] of cases) {
  if (!built.has(firmwareName)) built.set(firmwareName, firmware(firmwareName));
  const elf = built.get(firmwareName);
  if (!elf) {
    const reason = `${typeof scenarioName === 'string' ? scenarioName : scenarioName.name}: ${firmwareName === 'uno' ? 'AVR' : 'ARM'} toolchain unavailable`;
    if (process.env.MIMOP_REQUIRE_FIRMWARE === '1') throw new Error(`SKIP ${reason}`);
    console.log(`SKIP ${reason}`);
    continue;
  }
  const source = typeof scenarioName === 'string' ? readFileSync(join(examples, scenarioName), 'utf8') : scenarioName.source;
  const label = typeof scenarioName === 'string' ? scenarioName : scenarioName.name;
  const expected = report(elf, board, seed, limit, source);
  if (expected.capture) {
    const { passed, failure, log, warnings } = expected.outcome;
    if (label === 'frame timeout') {
      assert.equal(failure.kind, 'WaitTimeout');
      assert.equal(failure.recent_frames.length, 1);
      assert.equal(log.length, 1);
    } else if (label === 'unplugged send') {
      assert.equal(failure.kind, 'InputRejected');
      assert.equal(failure.site.line, 2);
    } else {
      assert.equal(passed, true);
      if (label === 'before link-up') assert.match(warnings.join(' '), /did not reach the firmware/);
    }
  }
  let random = 0x9e3779b9;
  for (const [schedule, budgets] of [
    ['fixed', (step) => [1, 997, 1e12][Math.min(step, 2)]],
    ['seeded', () => { random ^= random << 13; random ^= random >>> 17; random ^= random << 5; return 1 + (random >>> 0) % 1_000_000; }],
  ]) {
    // A run takes about 20 s; one schedule bounds the time of the suite.
    if (firmwareName === 'udp_echo' && schedule !== 'seeded') continue;
    const actual = webRun(elf, board, source, seed, limit, budgets);
    assert.equal(actual.result.status, 'done', `${label} ${schedule}`);
    if (expected.capture) compare(`${label} ${schedule} pcap`, expected.capture, Buffer.from(pcap(actual.frames)));
    compare(`${label} ${schedule} outcome`, expected.outcome, actual.result.outcome);
    compare(`${label} ${schedule} UART0`, expected.uart, actual.uart);
  }
  console.log(`PASS ${label} (${expected.outcome.passed ? 'passed' : `${expected.outcome.failure?.kind} at ${JSON.stringify(expected.outcome.failure?.site ?? null)}`})`);
  ran++;
}
if (ran === 0) throw new Error('No firmware toolchain available; equivalence did not run');

// Read only the fields emitted by InputScript::to_toml. Keeping this parser
// independent of the web exporter catches lost, reordered, or changed events.
function inputEvents(toml) {
  const events = [];
  let event;
  const lines = toml.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line || line.startsWith('#') || line === 'version = 1') continue;
    if (line === '[[event]]') { event = {}; events.push(event); continue; }
    const match = /^(\w+)\s*=\s*(.*)$/.exec(line);
    assert.ok(match && event, `unexpected input TOML line: ${line}`);
    const [, key, value] = match;
    assert.ok(['tick', 'gpio', 'level', 'button', 'pressed', 'uart', 'bytes', 'text', 'reset', 'adc', 'volts', 'ethernet'].includes(key), line);
    if (key === 'ethernet') assert.ok(['"plug"', '"unplug"'].includes(value), line);
    if (key === 'text' && value === '"""') {
      const body = [];
      while (++i < lines.length) {
        const end = lines[i].indexOf('"""');
        if (end >= 0) { body.push(lines[i].slice(0, end)); break; }
        body.push(lines[i]);
      }
      assert.ok(i < lines.length, 'unterminated multiline TOML text');
      event.text = body.join('\n');
    } else {
      event[key] = value.startsWith('[') || value.startsWith('"') || value === 'true' || value === 'false'
        ? JSON.parse(value) : Number(value);
    }
  }
  return events.map(({ tick, gpio, level, button, pressed, uart, bytes, text, reset, adc, volts, ethernet }) => ({
    tick,
    action: adc !== undefined ? { kind: 'adc', channel: adc, millivolts: (() => { const mv = volts * 1000; assert.ok(Number.isSafeInteger(mv), `non-millivolt ADC value: ${volts}`); return mv; })() }
      : ethernet !== undefined ? { kind: 'ethernet', plugged: ethernet === 'plug' }
      : gpio !== undefined ? { kind: 'gpio', pin: gpio, level }
      : button !== undefined ? { kind: 'button', name: button, pressed }
        : uart !== undefined ? { kind: 'uart', port: uart, bytes: bytes ?? Array.from(new TextEncoder().encode(text)) }
          : reset === true ? { kind: 'reset' } : assert.fail('unknown input action'),
  }));
}

function rng(seed) {
  let state = seed >>> 0;
  return () => {
    state ^= state << 13; state ^= state >>> 17; state ^= state << 5;
    return state >>> 0;
  };
}

function interactiveRun(elf, board, plan, seed) {
  const bridge = new wasm.EmulatorBridge(board);
  bridge.load_elf(readFileSync(elf));
  const next = rng(seed);
  const entries = [];
  const frames = [];
  const pending = [];
  let uart = '';
  let readyAt;
  let iteration = 0;
  const apply = (action) => {
    const tick = bridge.current_tick();
    if (action.kind === 'gpio') bridge.drive_gpio(action.pin, { high: 1, low: 0, release: -1 }[action.level]);
    else if (action.kind === 'ethernet') bridge.set_ethernet_cable(action.plugged);
    else if (action.kind === 'adc') bridge.set_adc_millivolts(action.channel, action.millivolts);
    else if (action.kind === 'button') bridge.set_button(action.name, action.pressed);
    else if (action.kind === 'reset') bridge.board_reset();
    else if (action.kind === 'uart') { pending.push(...action.bytes); return; }
    else assert.fail(`unsupported plan action: ${action.kind}`);
    entries.push({ tick, action });
  };
  // The worker offers at most one 512-byte wire load per run iteration.
  const offerUart = () => {
    if (!pending.length) return;
    const tick = bridge.current_tick();
    const chunk = Uint8Array.from(pending.slice(0, 512));
    const summary = JSON.parse(bridge.push_uart_rx_bytes(0, chunk));
    assert.equal(summary.accepted + summary.rejected, chunk.length);
    if (summary.accepted) {
      entries.push({ tick, action: { kind: 'uart', port: 0, bytes: Array.from(chunk.slice(0, summary.accepted)) } });
      pending.splice(0, summary.accepted);
    }
    assert.ok(summary.retryable || summary.rejected === 0, `UART rejected at tick ${tick}: ${summary.reason}`);
  };
  while (bridge.current_tick() < plan.endTick) {
    offerUart();
    const remaining = plan.endTick - bridge.current_tick();
    const sliceSize = Math.min(remaining, iteration % 5 === 2 ? 1 : 1 + next() % 300_000);
    const before = bridge.current_tick();
    bridge.run_slice(sliceSize);
    assert.ok(bridge.current_tick() > before, `${board}: run_slice stalled at ${before}`);
    uart += bridge.drain_uart_tx_string(0);
    frames.push(...decodeFrames(bridge.drain_ethernet_frames()));
    if (readyAt === undefined && /ready\r?\n/.test(uart)) readyAt = iteration;
    if (bridge.current_tick() < plan.endTick) {
      for (const action of plan.actions(iteration, readyAt)) apply(action);
    }
    iteration++;
  }
  uart += bridge.drain_uart_tx_string(0);
  assert.equal(pending.length, 0, `${board}: ${pending.length} UART bytes still pending at ${plan.endTick}`);
  assert.ok(entries.length > 0, `${board}: no inputs applied`);
  return { entries, frames, endTick: plan.endTick, uart, gpio: JSON.parse(bridge.gpio_snapshot_json()), sysClkHz: bridge.sys_clk_hz() };
}

function recordedActions(name, seed) {
  const next = rng(seed ^ 0xa5a5a5a5);
  const gap = () => 1 + next() % 3;
  const gpio = (pin, level) => ({ kind: 'gpio', pin, level });
  const reset = { kind: 'reset' };
  let steps;
  let afterReady = false;
  let endTick;
  switch (name) {
    case 'eth_ping': {
      endTick = 9_000_000;
      const a = gap(), b = a + gap(), c = b + gap();
      const cable = plugged => ({ kind: 'ethernet', plugged });
      steps = [[a, cable(true)], [b, cable(false)], [c, cable(true)]];
      break;
    }
    case 's1': {
      afterReady = true; endTick = 2_500_000;
      const a = gap(), b = a + gap(), c = b + gap(), d = c + gap();
      steps = [[a, gpio(2, 'high')], [b, gpio(2, 'release')], [c, reset], [d, gpio(2, 'high')]];
      break;
    }
    case 's6': {
      endTick = 2_000_000;
      const a = gap(), b = a + gap(), c = b + gap(), d = c + gap();
      steps = [[a, gpio(3, 'high')], [b, gpio(3, 'low')], [b, gpio(3, 'high')],
        [c, gpio(3, 'release')], [d, gpio(3, 'high')], [d + 1, gpio(3, 'low')]];
      break;
    }
    case 's3': {
      afterReady = true; endTick = 9_000_000;
      const a = gap(), b = a + gap(), c = b + gap();
      const bytes = Array.from(new TextEncoder().encode('READ\n'.repeat(125)));
      steps = [[a, { kind: 'adc', channel: 0, millivolts: 2500 }],
        [a, { kind: 'uart', port: 0, bytes: [82, 69, 65, 68, 10] }],
        [a, gpio(2, 'high')], [b, { kind: 'adc', channel: 0, millivolts: 500 }],
        [c, { kind: 'uart', port: 0, bytes }]];
      break;
    }
    case 'uno': {
      afterReady = true; endTick = 500_000;
      const a = gap(), b = a + gap(), c = b + gap();
      steps = [[a, gpio(17, 'high')], [b, reset], [c, gpio(17, 'high')]];
      break;
    }
    case 'irq_demo': {
      afterReady = true; endTick = 2_500_000;
      const a = gap(), b = a + gap(), c = b + gap();
      steps = [[a, { kind: 'uart', port: 0, bytes: [120] }],
        [b, { kind: 'button', name: 'B1', pressed: true }],
        [c, { kind: 'button', name: 'B1', pressed: false }]];
      break;
    }
    case 'generic': {
      endTick = 600_000;
      const a = gap(), b = a + gap();
      steps = [[a, gpio(2, 'high')], [b, gpio(3, 'low')]];
      break;
    }
    default: assert.fail(name);
  }
  return { endTick, actions: (iteration, readyAt) => steps.filter(([offset]) =>
    iteration === (afterReady ? readyAt + offset : offset)).map(([, action]) => action) };
}

function inputAction(action) {
  switch (action.kind) {
    case 'ethernet': return `Ethernet(Cable(${action.plugged}))`;
    // Rust's Debug for f64 always prints a fractional part.
    case 'adc': return `Adc { channel: ${action.channel}, volts: ${action.millivolts % 1000 === 0 ? `${action.millivolts / 1000}.0` : action.millivolts / 1000} }`;
    case 'gpio': return `Gpio { pin: Number(${action.pin}), level: ${action.level[0].toUpperCase()}${action.level.slice(1)} }`;
    case 'reset': return 'Reset';
    case 'button': return `Button { name: "${action.name}", pressed: ${action.pressed} }`;
    case 'uart': return `Uart { port: ${action.port}, bytes: [${action.bytes.join(', ')}], baud: None }`;
    default: assert.fail(action.kind);
  }
}

for (const [name, board, seed] of [['eth_ping', 'nucleo-h743zi2', 29], ['s1', 'pico', 31], ['s6', 'pico', 67], ['s3', 'pico', 83], ['uno', 'arduino-uno', 103], ['irq_demo', 'nucleo-f411re', 109], ['generic', 'pico2', 127]]) {
  const elf = built.get(name);
  if (!elf) {
    const reason = `recorded ${name}: ${name === 'uno' ? 'AVR' : 'ARM'} toolchain unavailable`;
    if (process.env.MIMOP_REQUIRE_FIRMWARE === '1') throw new Error(`SKIP ${reason}`);
    console.log(`SKIP ${reason}`);
    continue;
  }
  const label = `recorded ${name}`;
  const interactive = interactiveRun(elf, board, recordedActions(name, seed), seed);
  if (name === 'eth_ping') assert.ok(interactive.frames.length, 'expected an ARP request');
  if (name === 's3') {
    assert.ok(interactive.uart.includes('TEMP OK'), 's3 must observe high ADC input');
    assert.ok(interactive.uart.includes('TEMP LOW'), 's3 must observe low ADC input');
  }
  if (name === 'irq_demo') {
    assert.ok(interactive.uart.includes('x'), 'irq_demo must echo the UART input');
    assert.ok(interactive.uart.includes('B'), 'irq_demo must report the B1 press');
  }
  writeFileSync(join(temp, 'rec.toml'), toInputScriptToml(interactive.entries, { board, endTick: interactive.endTick, sysClkHz: interactive.sysClkHz }));
  const replay = cli(['run', elf, '--board', board, '--input', 'rec.toml', '--record-input', 'out.toml', '--timeout', `${interactive.endTick}tick`, '--verbose',
    ...(name === 'eth_ping' ? ['--pcap', 'replay.pcap'] : [])]);
  if (name === 'eth_ping' && replay.status === 0) compare(`${label} TOML pcap`, Buffer.from(pcap(interactive.frames)), readFileSync(join(temp, 'replay.pcap')));
  assert.equal(replay.status, 0, `${label} CLI replay: ${replay.error ?? replay.stderr}`);
  compare(`${label} TOML UART0`, interactive.uart, replay.stdout);
  compare(`${label} TOML GPIO`, summaryGpio(interactive.gpio), cliGpio(replay.stderr));
  compare(`${label} applied TOML events`, interactive.entries, inputEvents(readFileSync(join(temp, 'out.toml'), 'utf8')));
  const source = toScenarioTs(interactive.entries, { board, sysClkHz: interactive.sysClkHz, endTick: interactive.endTick });
  const expected = report(elf, board, String(seed), undefined, source, true);
  assert.equal(expected.outcome.passed, true, `${label} CLI scenario: ${JSON.stringify(expected.outcome.failure)}`);
  compare(`${label} CLI scenario inputs`, interactive.entries.map(({ tick, action }, index) => ({ index, tick, action: inputAction(action) })),
    expected.outcome.inputs.map(({ index, tick, action }) => ({ index, tick, action })));
  compare(`${label} CLI scenario UART0`, interactive.uart, expected.uart);
  compare(`${label} CLI scenario GPIO`, summaryGpio(interactive.gpio), expected.gpio);
  let random = seed;
  for (const [schedule, budgets] of [
    ['fixed', (step) => [1, 997, 1e12][Math.min(step, 2)]],
    ['seeded', () => { random ^= random << 13; random ^= random >>> 17; random ^= random << 5; return 1 + (random >>> 0) % 1_000_000; }],
  ]) {
    const actual = webRun(elf, board, source, String(seed), undefined, budgets);
    assert.equal(actual.result.status, 'done', `${label} ${schedule}`);
    assert.equal(actual.result.outcome.passed, true, `${label} ${schedule}: ${JSON.stringify(actual.result.outcome.failure)}`);
    if (expected.capture) compare(`${label} ${schedule} pcap`, expected.capture, Buffer.from(pcap(actual.frames)));
    compare(`${label} ${schedule} outcome`, expected.outcome, actual.result.outcome);
    compare(`${label} ${schedule} UART0`, interactive.uart, actual.uart);
    compare(`${label} ${schedule} frames`, interactive.frames, actual.frames);
    compare(`${label} ${schedule} GPIO`, interactive.gpio, actual.gpio);
  }
  console.log(`PASS ${label}`);
}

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
