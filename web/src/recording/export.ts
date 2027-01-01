import type { RecordedInput } from "./types";
import { replayFlags, type LiveBoot } from "../boot/bootConfig.ts";

const printable = (bytes: number[]) => bytes.every((b) => (b >= 32 && b <= 126) || b === 10 || b === 13 || b === 9);
const text = (bytes: number[]) => String.fromCharCode(...bytes);
// JSON escapes are valid in both TS and TOML basic strings; TOML additionally
// forbids a raw DEL, and U+2028/2029 are escaped for readability.
const quoted = (value: string) => JSON.stringify(value).replace(/[\u007f\u2028\u2029]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);

export function toInputScriptToml(entries: RecordedInput[], opts: { board: string; endTick?: number; sysClkHz?: number; liveBoot?: LiveBoot }): string {
  const endTick = opts.endTick ?? 0;
  const timed = endTick > 0;
  const lines = [`# Recorded in the mimop web UI. Replay: mimop run <firmware> --board ${opts.board} --input <file>${replayFlags(opts.liveBoot)}${timed ? ` --timeout ${endTick}tick` : ""}`];
  if (timed && opts.sysClkHz && opts.sysClkHz > 0) lines.push(`# Recording ended at tick ${endTick} (${formatTick(endTick, opts.sysClkHz)})`);
  lines.push("version = 1");
  for (const { tick, action } of entries) {
    lines.push("");
    if (action.kind === "uart" && printable(action.bytes)) lines.push(`# ${quoted(text(action.bytes))}`);
    lines.push("[[event]]", `tick = ${tick}`);
    switch (action.kind) {
      case "gpio": lines.push(`gpio = ${action.pin}`, `level = ${quoted(action.level)}`); break;
      case "spi":
        lines.push(`spi = { ${Object.entries(action.transfer).filter(([, v]) => v !== undefined).map(([k, v]) => `${k} = ${JSON.stringify(v)}`).join(", ")} }`);
        break;
      case "i2c":
        lines.push(`i2c = { ${Object.entries(action.transfer).filter(([, v]) => v !== undefined).map(([k, v]) => `${k} = ${JSON.stringify(v)}`).join(", ")} }`);
        break;
      case "adc": lines.push(`adc = ${action.channel}`, `volts = ${action.millivolts % 1000 === 0 ? `${action.millivolts / 1000}.0` : action.millivolts / 1000}`); break;
      case "button": lines.push(`button = ${quoted(action.name)}`, `pressed = ${action.pressed}`); break;
      case "uart": lines.push(`uart = ${action.port}`, `bytes = [${action.bytes.join(", ")}]`); break;
      case "usb_peer": lines.push('usb = "peer"', `text = ${quoted(action.spec)}`, `bytes = [${action.bytes.join(", ")}]`); break;
      case "usb_cable": lines.push(`usb = "${action.plugged ? "plug" : "unplug"}"`); break;
      case "usb_dtr": lines.push('usb = "dtr"', `dtr = ${action.high}`); break;
      case "usb_serial": lines.push('usb = "serial"', `bytes = [${action.bytes.join(", ")}]`); break;
      case "ethernet": lines.push(`ethernet = "${action.plugged ? "plug" : "unplug"}"`); break;
      case "reset": lines.push("reset = true"); break;
    }
  }
  return lines.join("\n") + "\n";
}

export function formatTick(tick: number, hz: number): string {
  const ns = BigInt(tick) * 1000000000n;
  const rate = BigInt(hz);
  const [den, unit] = ns >= rate * 1000000n ? [rate * 1000000n, "ms"] : ns >= rate * 1000n ? [rate * 1000n, "us"] : [rate, "ns"];
  const whole = ns / den;
  let rem = ns % den;
  if (rem === 0n) return `${whole}${unit}`;
  let fraction = "";
  for (let i = 0; i < 18; i++) {
    rem *= 10n;
    fraction += String(rem / den);
    rem %= den;
    if (rem === 0n) break;
  }
  if (rem === 0n) return `${whole}.${fraction}${unit}`;
  const gcd = (a: bigint, b: bigint): bigint => b === 0n ? a : gcd(b, a % b);
  const divisor = gcd(ns, den);
  return `${ns / divisor}/${den / divisor}${unit}`;
}

export function toScenarioTs(entries: RecordedInput[], opts: { board: string; sysClkHz: number; endTick: number; pinLabel?: (pin: number) => string | undefined; liveBoot?: LiveBoot }): string {
  const lines = [
    `// Recorded in the mimop web UI on ${opts.board} (${opts.sysClkHz} Hz). Replays each input at its recorded tick.`,
    `// Replay with: mimop run <firmware> --board ${opts.board} --scenario <file>${replayFlags(opts.liveBoot)}`,
    'import type { Scenario } from "mimop-scenario";',
    `export default async function (s: Scenario<${quoted(opts.board)}>) {`,
    `  const HZ = ${opts.sysClkHz}n;`,
    "  // Inputs land on the first step boundary at or after the tick (DESIGN.md §13.5).",
    "  const at = async (tick: bigint) => {",
    "    const now = s.now().tick;",
    // hz < 1e15 makes ceil(floor(deltaTicks * 1e15 / hz) * hz / 1e15) equal deltaTicks.
    "    if (tick > now) await s.sleep(`${((tick - now) * 1000000000000000n) / HZ}fs`);",
    "  };",
  ];
  let lastTick = -1;
  for (const { tick, action } of entries) {
    if (tick !== lastTick && tick > 0) lines.push(`  await at(${tick}n); // ${formatTick(tick, opts.sysClkHz)}`);
    lastTick = tick;
    switch (action.kind) {
      case "spi": lines.push(`  s.spi(${JSON.stringify(action.transfer)});`); break;
      case "i2c": lines.push(`  s.i2c(${JSON.stringify(action.transfer)});`); break;
      case "gpio": {
        const call = action.level === "release" ? "release()" : `set(${action.level === "high"})`;
        const label = opts.pinLabel?.(action.pin);
        lines.push(`  s.gpio(${action.pin}).${call};${label ? ` // ${label}` : ""}`);
        break;
      }
      case "adc": lines.push(`  s.adc(${action.channel}).setMillivolts(${action.millivolts});`); break;
      case "button": lines.push(`  s.button(${quoted(action.name)}).${action.pressed ? "press" : "release"}();`); break;
      case "ethernet": lines.push(`  s.ethernet.${action.plugged ? "plug" : "unplug"}();`); break;
      case "reset": lines.push("  s.reset();"); break;
      case "uart": lines.push(`  s.uart(${action.port}).send(${printable(action.bytes) ? quoted(text(action.bytes)) : `[${action.bytes.join(", ")}]`});`); break;
    }
  }
  if (opts.endTick > lastTick && opts.endTick > 0) lines.push(`  await at(${opts.endTick}n); // ${formatTick(opts.endTick, opts.sysClkHz)} (end of recording)`);
  lines.push("}");
  return lines.join("\n") + "\n";
}

