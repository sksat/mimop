declare const process: { env: { CI?: string } };
// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { existsSync, readFileSync } from "node:fs";
// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { createHash } from "node:crypto";
import { expect, it } from "vitest";
import { BOARDS } from "./boards";
import type { Sample } from "./samples";

const manifestPath = "public/firmware/manifest.json";
const available = existsSync(manifestPath);
it.skipIf(!available && !process.env.CI)("built sample manifest and ELFs match", () => {
  expect(available).toBe(true);
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as {
    samples: Sample[];
  };
  const families = [
    ["pico", "xiao-rp2040"],
    ["pico2", "xiao-rp2350"],
    ["arduino-uno"],
    ["nucleo-f411re"],
    ["nucleo-l476rg"],
    ["nucleo-f446re"],
    ["nucleo-g071rb"],
    ["nucleo-h743zi2", "nucleo-h753zi"],
    ["blue-pill"],
  ];
  for (const sample of manifest.samples) {
    const bytes = readFileSync(`public/firmware/${sample.file}`);
    expect(bytes.length, sample.id).toBe(sample.size);
    expect(createHash("sha256").update(bytes).digest("hex"), sample.id)
      .toBe(sample.sha256);
    expect(sample.license, sample.id).toBe(sample.id.endsWith("-freertos") ? "MPL-2.0 AND MIT" : "MPL-2.0");
    for (const board of sample.boards) {
      expect(BOARDS.map((entry) => entry.id)).toContain(board);
    }
  }
  for (const family of families) {
    const entries = manifest.samples.filter((sample) =>
      sample.boards.some((board) => family.includes(board)),
    );
    expect(entries.some((sample) => family.includes("nucleo-l476rg") ? sample.id === "l476-hello" : sample.id.includes("blink")), family.join(","))
      .toBe(true);
    expect(entries.some((sample) => sample.id.includes("uart")), family.join(","))
      .toBe(true);
  }
  for (const id of ["scenario-s1", "scenario-s2", "scenario-s3", "scenario-s6", "scenario-uno", "nucleo-freertos", "f446-freertos", "g071-freertos", "f446-uart-irq", "g071-uart-exti", "h743-hello", "h743-blink", "h743-uart-exti", "bluepill-blink", "bluepill-adc", "bluepill-uart-irq", "bluepill-freertos"]) {
    expect(manifest.samples.map((sample) => sample.id)).toContain(id);
  }
});
