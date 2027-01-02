declare const process: { env: { CI?: string } };
// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { existsSync, readFileSync } from "node:fs";
// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { createHash } from "node:crypto";
import { expect, it } from "vitest";
import { BOARDS } from "./boards";
import { EmulatorBridge, parse_project } from "../bindings/pkg-node/mimop_wasm";
import type { Sample } from "./samples";

const manifestPath = "public/firmware/manifest.json";
const available = existsSync(manifestPath);
it.skipIf(!available && !process.env.CI)("built sample manifest and ELFs match", () => {
  expect(available).toBe(true);
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as {
    samples: (Sample & { projects:string[] })[];
  };
  for (const sample of manifest.samples) {
    expect(sample).not.toHaveProperty("boards");
    sample.boards = sample.projects.flatMap(path => {
      const project = JSON.parse(parse_project(readFileSync("samples/"+path,"utf8")));
      const boards: { file: string }[] = project.network?.boards ?? [project];
      expect(boards.map(({ file }) => file)).toContain(sample.file);
      return project.boards;
    });
  }
  const families = [
    ["pico", "xiao-rp2040"],
    ["pico2", "xiao-rp2350"],
    ["arduino-uno"],
    ["arduino-nano"],
    ["nucleo-f411re"],
    ["nucleo-l476rg"],
    ["nucleo-f446re"],
    ["nucleo-g071rb"],
    ["nucleo-h743zi2", "nucleo-h753zi"],
    ["blue-pill"],
    ["xiao-ch32x035"],
    ["nrf52840-dk"], ["nrf52840-dongle"], ["xiao-nrf52840"],
  ];
  const licenses = new Map<string, string>();
  const requireSamples = (license: string, ...ids: string[]) => {
    for (const id of ids) licenses.set(id, license);
  };
  requireSamples("MIT", "embassy-nucleo-f411re-blink", "embassy-blue-pill-blink",
    "embassy-nucleo-f411re-usart", "embassy-nucleo-g071rb-usart");
  requireSamples("MPL-2.0 AND MIT", "xiao-ch32x035-blink-uart", "embassy-nucleo-f446re-blink",
    "embassy-nucleo-l476rg-blink", "embassy-nucleo-h743zi2-blink",
    "nucleo-freertos", "f446-freertos", "bluepill-freertos");
  requireSamples("MPL-2.0 AND MIT AND (GPL-3.0-or-later WITH GCC-exception-3.1)", "g071-freertos");
  requireSamples("MPL-2.0 AND MIT AND BSD-3-Clause", "embassy-rp2040-hello", "embassy-rp2040-usb-serial", "embassy-rp2350-usb-serial");
  requireSamples("MPL-2.0 AND MIT AND BSD-3-Clause", "embassy-nrf52840-dk-blink",
    "embassy-nrf52840-dk-button", "embassy-xiao-nrf52840-blink");
  requireSamples("MPL-2.0", "nrf52840-dongle-blink", "nrf52840-dongle-uart");
  requireSamples("Apache-2.0 AND BSD-3-Clause AND LicenseRef-picolibc AND (GPL-3.0-or-later WITH GCC-exception-3.1)",
    "zephyr-pico-shell", "zephyr-pico2-shell", "zephyr-nucleo-f411re-shell",
    "zephyr-nucleo-h743zi2-shell", "zephyr-pico-philosophers", "zephyr-nucleo-f411re-philosophers");
  // Skipped locally without Go.
  if (process.env.CI || manifest.samples.some(sample => sample.id === "dma-cpu-gamepico"))
    requireSamples("MIT AND BSD-3-Clause", "dma-cpu-gamepico");
  if (process.env.CI) {
    const ids = manifest.samples.map(sample => sample.id);
    for (const id of licenses.keys()) expect(ids).toContain(id);
    expect(new Set(manifest.samples.map(sample => sample.license)))
      .toEqual(new Set(["MPL-2.0", ...licenses.values()]));
  }
  for (const sample of manifest.samples) {
    const bytes = readFileSync(`public/firmware/${sample.file}`);
    expect(bytes.includes(".debug_info"), sample.id).toBe(false);
    if (sample.id.startsWith("embassy-") && !sample.id.startsWith("embassy-rp")) {
      expect(bytes.includes("_SEGGER_RTT"), sample.id).toBe(true);
      expect(bytes.includes(".defmt"), sample.id).toBe(true);
    }
    expect(bytes.length, sample.id).toBe(sample.size);
    expect(createHash("sha256").update(bytes).digest("hex"), sample.id)
      .toBe(sample.sha256);
    expect(sample.license, sample.id).toBe(licenses.get(sample.id) ?? "MPL-2.0");
    for (const board of sample.boards) {
      expect(BOARDS.map((entry) => entry.id)).toContain(board);
    }
  }
  for (const [chip, board] of [["rp2040", "pico"], ["rp2350", "pico2"]]) {
    expect(manifest.samples.find(s => s.id === `embassy-${chip}-usb-serial`)?.boards).toEqual([board]);
  }
  for (const family of families) {
    const entries = manifest.samples.filter((sample) =>
      sample.boards.some((board) => family.includes(board)),
    );
    expect(entries.some((sample) => family.includes("nucleo-l476rg") ? sample.id === "l476-hello" : sample.id.includes("blink")), family.join(","))
      .toBe(true);
    if (family.some(board => board.includes("nrf52840"))) continue;
    expect(entries.some((sample) => sample.id.includes("uart")), family.join(","))
      .toBe(true);
  }
  for (const id of ["press", "scenario-s1", "scenario-s2", "scenario-s3", "scenario-s6", "scenario-s7", "scenario-uno", "f446-uart-irq", "g071-uart-exti", "h743-hello", "h743-blink", "h743-uart-exti", "bluepill-blink", "bluepill-adc", "bluepill-uart-irq"]) {
    expect(manifest.samples.map((sample) => sample.id)).toContain(id);
  }
});

for (const [board, chip] of [["pico", "rp2040"], ["pico2", "rp2350"]]) {
  const file = `public/firmware/embassy-${chip}-usb-serial.elf`;
  it.skipIf(!existsSync(file) && !process.env.CI)(`${board} echoes USB serial through WASM`, () => {
    const bridge = new EmulatorBridge(board);
    try {
      bridge.load_elf(new Uint8Array(readFileSync(file)));
      bridge.usb_cable(true);
      for (let i = 0; i < 60 && !bridge.usb_state_json()?.includes("ready"); i++) bridge.run_slice(1_000_000);
      expect(JSON.parse(bridge.usb_state_json()!)).toEqual({ cable:true, status:"ready" });
      bridge.usb_dtr(true);
      const line = new TextEncoder().encode("hello USB\n");
      expect(bridge.usb_serial(line)).toBe(line.length);
      bridge.run_slice(1_000_000);
      expect(Array.from(bridge.drain_usb_tx_bytes())).toEqual(Array.from(line));
    } finally {
      bridge.free();
    }
  }, 15000);
}
