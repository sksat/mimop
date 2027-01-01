import { describe, expect, it } from "vitest";
import { toInputScriptToml, toScenarioTs } from "./export";
import type { RecordedInput } from "./types";

const entries: RecordedInput[] = [
  { tick: 154250, action: { kind: "gpio", pin: 2, level: "high" } },
  { tick: 200000, action: { kind: "gpio", pin: 2, level: "release" } },
  { tick: 200000, action: { kind: "reset" } },
  { tick: 200000, action: { kind: "uart", port: 0, bytes: [104, 105, 10] } },
  { tick: 200000, action: { kind: "button", name: "key", pressed: true } },
];

describe("recording export", () => {
  it("includes live boot and MMIO flags in TOML and scenario guidance", () => {
    const liveBoot = { mode: "rom-flash" as const, mmio: "lenient" as const, soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
    expect(toInputScriptToml([], { board: "pico", liveBoot })).toContain("--mmio lenient --boot rom-flash --bootrom <bootrom.bin>");
    expect(toScenarioTs([], { board: "pico", sysClkHz: 125_000_000, endTick: 0, liveBoot })).toContain("--scenario <file> --mmio lenient --boot rom-flash --bootrom <bootrom.bin> --revision B2");
  });
  it("exports ADC values as TOML floats and integer millivolt scenario calls", () => {
    const adc: RecordedInput[] = [0, 1, 1650, 3000, 3300, 5000].map((millivolts) => ({ tick: 0, action: { kind: "adc", channel: 2, millivolts } }));
    const toml = toInputScriptToml(adc, { board: "pico" });
    for (const volts of ["0.0", "0.001", "1.65", "3.0", "3.3", "5.0"]) expect(toml).toContain(`volts = ${volts}\n`);
    expect(toml.match(/adc = 2/g)).toHaveLength(6);
    expect(toScenarioTs(adc, { board: "pico", sysClkHz: 125000000, endTick: 0 })).toContain("s.adc(2).setMillivolts(1650);");
  });
  it("exports Nucleo ADC1 inputs for CLI and scenario replay", () => {
    const adc: RecordedInput[] = [{ tick: 0, action: { kind: "adc", channel: 11, millivolts: 1650 } }];
    expect(toInputScriptToml(adc, { board: "nucleo-f411re" })).toContain("adc = 11\nvolts = 1.65");
    expect(toScenarioTs(adc, { board: "nucleo-f411re", sysClkHz: 16000000, endTick: 0 })).toContain("s.adc(11).setMillivolts(1650);");
  });
  it("includes the exact recording end tick in TOML guidance", () => {
    expect(toInputScriptToml([], { board: "pico", endTick: 250000, sysClkHz: 125000000 })).toContain("--input <file> --timeout 250000tick\n# Recording ended at tick 250000 (2ms)");
  });
  it("writes the pico scenario with one wait per tick", () => {
    expect(toScenarioTs(entries, { board: "pico", sysClkHz: 125000000, endTick: 250000, pinLabel: () => "GP2" })).toBe(`// Recorded in the mimop web UI on pico (125000000 Hz). Replays each input at its recorded tick.
// Replay with: mimop run <firmware> --board pico --scenario <file>
import type { Scenario } from "mimop-scenario";
export default async function (s: Scenario<"pico">) {
  const HZ = 125000000n;
  // Inputs land on the first step boundary at or after the tick (DESIGN.md §13.5).
  const at = async (tick: bigint) => {
    const now = s.now().tick;
    if (tick > now) await s.sleep(\`\${((tick - now) * 1000000000000000n) / HZ}fs\`);
  };
  await at(154250n); // 1.234ms
  s.gpio(2).set(true); // GP2
  await at(200000n); // 1.6ms
  s.gpio(2).release(); // GP2
  s.reset();
  s.uart(0).send("hi\\n");
  s.button("key").press();
  await at(250000n); // 2ms (end of recording)
}
`);
  });

  it("writes replayable TOML with escaped strings and UART text comments", () => {
    expect(toInputScriptToml([{ tick: 0, action: { kind: "button", name: 'a"\\b', pressed: false } }, { tick: 1, action: { kind: "uart", port: 0, bytes: [104, 105, 10] } }], { board: "pico" })).toBe(`# Recorded in the mimop web UI. Replay: mimop run <firmware> --board pico --input <file>
version = 1

[[event]]
tick = 0
button = "a\\"\\\\b"
pressed = false

# "hi\\n"
[[event]]
tick = 1
uart = 0
bytes = [104, 105, 10]
`);
  });

  it("handles empty recordings and binary UART", () => {
    expect(toInputScriptToml([], { board: "arduino-uno" })).toContain("version = 1\n");
    const ts = toScenarioTs([{ tick: 0, action: { kind: "uart", port: 0, bytes: [0, 255] } }], { board: "arduino-uno", sysClkHz: 16000000, endTick: 1 });
    expect(ts).toContain("s.uart(0).send([0, 255]);");
    expect(ts).toContain("await at(1n); // 62.5ns (end of recording)");
    expect(toScenarioTs([], { board: "pico2", sysClkHz: 150000000, endTick: 0 })).not.toContain("await at(");
  });

  it("uses femtosecond ceilings that map back to each tick delta", () => {
    const hz = 150000000n;
    expect((1n * 1000000000000000n) / hz).toBe(6666666n);
    let seed = 1234567n;
    for (let i = 0; i < 500; i++) {
      seed = (seed * 1103515245n + 12345n) % 2147483648n;
      const ticks = seed + 1n;
      const fs = (ticks * 1000000000000000n) / hz;
      expect((fs * hz + 1000000000000000n - 1n) / 1000000000000000n).toBe(ticks);
    }
    expect(toScenarioTs([{ tick: 1, action: { kind: "reset" } }], { board: "xiao-rp2350", sysClkHz: 150000000, endTick: 1 })).toContain("await at(1n); // 20/3ns");
  });
});

it("exports cable changes", () => {
  const inputs = [true, false].map((plugged, tick) => ({ tick, action: { kind: "ethernet" as const, plugged } }));
  const opts = { board: "nucleo-h743zi2", sysClkHz: 64000000, endTick: 2 };
  for (const verb of ["plug", "unplug"]) {
    expect(toInputScriptToml(inputs, opts)).toContain(`ethernet = "${verb}"`);
    expect(toScenarioTs(inputs, opts)).toContain(`s.ethernet.${verb}();`);
  }
});

it("exports the MB1364 ADC2 pad number unchanged", () => {
  const adc: RecordedInput[] = [{ tick: 0, action: { kind: "adc", channel: 31, millivolts: 825 } }];
  expect(toInputScriptToml(adc, { board: "nucleo-h743zi2" })).toContain("adc = 31\nvolts = 0.825");
  expect(toScenarioTs(adc, { board: "nucleo-h743zi2", sysClkHz: 64000000, endTick: 0 })).toContain("s.adc(31).setMillivolts(825);");
});

it("exports USB cable, DTR and binary serial input", () => {
  const toml = toInputScriptToml([
    {tick:0,action:{kind:"usb_cable",plugged:true}},
    {tick:1,action:{kind:"usb_dtr",high:true}},
    {tick:2,action:{kind:"usb_serial",bytes:[0,255]}},
    {tick:3,action:{kind:"usb_cable",plugged:false}},
  ], {board:"pico"});
  expect(toml).toContain('usb = "plug"');
  expect(toml).toContain('usb = "dtr"\ndtr = true');
  expect(toml).toContain('usb = "serial"\nbytes = [0, 255]');
  expect(toml).toContain('usb = "unplug"');
});

it("exports a report for a keyboard on hub port one", () => {
  const report: RecordedInput = { tick: 24, action: { kind: "usb_peer", spec: "input:1", bytes: [0,0,4,0,0,0,0,0] } };
  expect(toInputScriptToml([report], { board: "xiao-ch32x035" })).toContain('tick = 24\nusb = "peer"\ntext = "input:1"\nbytes = [0, 0, 4, 0, 0, 0, 0, 0]');
});
