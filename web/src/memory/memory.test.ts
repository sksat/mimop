// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { elfParts, type Part } from "./elf";
import { blockHeights, formatSize, offsetIn, regionUse } from "./layout";
import { BOARD_MEMORY } from "./regions";

const elf = (name: string) => elfParts(new Uint8Array(readFileSync(`public/firmware/${name}.elf`)));
const KB = 1024;

describe("elfParts", () => {
  it("lists initialized data in RAM and its initial values in flash", () => {
    const parts = elf("zephyr-nucleo-f411re-philosophers");
    expect(parts).toContainEqual({ kind: "data", start: 0x2000_0000, size: 0x48 });
    const initial = parts.filter(p => p.kind === "initial");
    expect(initial.map(p => p.size)).toContain(0x48);
    expect(initial.every(p => p.start >= 0x0800_0000 && p.start < 0x0808_0000)).toBe(true);
  });

  it("tells code, constants, zeroed and uninitialized RAM apart", () => {
    const kinds = new Set(elf("zephyr-nucleo-f411re-philosophers").map(p => p.kind));
    expect(kinds).toEqual(new Set(["code", "constants", "data", "initial", "zero", "noinit"]));
  });

  it("does not take heap descriptors for a heap", () => {
    expect(elf("zephyr-nucleo-h743zi2-shell").map(p => p.kind)).not.toContain("heap");
  });

  it("returns nothing for other files and cut-off headers", () => {
    expect(elfParts(new Uint8Array([1, 2, 3]))).toEqual([]);
    const cut = new Uint8Array(readFileSync("public/firmware/h743-hello.elf")).slice(0, 400);
    expect(elfParts(cut)).toEqual([]);
  });

  it("accepts a view into a larger buffer", () => {
    const file = new Uint8Array(readFileSync("public/firmware/h743-hello.elf"));
    const padded = new Uint8Array(file.length + 7);
    padded.set(file, 7);
    expect(elfParts(padded.subarray(7))).toEqual(elf("h743-hello"));
  });
});

describe("regionUse", () => {
  const region = { name: "SRAM", base: 0x2000_0000, size: 16 * KB };
  const part = (kind: Part["kind"], start: number, size: number): Part => ({ kind, start, size });

  it("covers the whole region without holes", () => {
    const parts = [part("zero", 0x2000_0400, 0x1000), part("data", 0x2000_0000, 0x3f0), part("stack", 0x2000_3000, 0x800)];
    const { blocks, used } = regionUse(region, parts);
    expect(blocks.map(b => b.kind)).toEqual(["data", "zero", "free", "stack", "free"]);
    let at = region.base;
    for (const block of blocks) {
      expect(block.start).toBe(at);
      at += block.size;
    }
    expect(at).toBe(region.base + region.size);
    expect(used).toBe(0x3f0 + 0x1000 + 0x800);
  });

  it("ignores overlap, other regions and what lies past the end", () => {
    const parts = [part("zero", 0x2000_0000, 0x100), part("heap", 0x2000_0080, 0x100), part("code", 0x0800_0000, 64), part("stack", 0x2000_3f00, 0x1000)];
    expect(regionUse(region, parts).used).toBe(0x180 + 0x100);
  });

  it("finds memory through its second address", () => {
    const sram2 = BOARD_MEMORY["nucleo-l476rg"][2];
    expect(offsetIn(sram2, 0x1000_0010)).toBe(0x10);
    expect(regionUse(sram2, [part("data", 0x1000_0000, 512)]).blocks[0]).toEqual({ kind: "data", start: 0x2001_8000, size: 512 });
  });

  it.each(Object.entries(BOARD_MEMORY))("%s regions do not overlap", (_, regions) => {
    const sorted = [...regions].sort((a, b) => a.base - b.base);
    sorted.slice(1).forEach((r, i) => expect(r.base).toBeGreaterThanOrEqual(sorted[i].base + sorted[i].size));
  });
});

it("keeps every block readable and folds free space", () => {
  const blocks = [
    { kind: "code" as const, start: 0, size: 100_000 }, { kind: "initial" as const, start: 100_000, size: 4 },
    { kind: "free" as const, start: 100_004, size: 4_000_000 },
  ];
  const heights = blockHeights(blocks, 320);
  expect(Math.min(...heights)).toBeGreaterThanOrEqual(34);
  expect(heights.reduce((a, b) => a + b)).toBeCloseTo(320);
  expect(heights[2]).toBe(40);
});

it("formats sizes", () => {
  expect([4, 1024, 19251, 512 * KB, 2048 * KB].map(formatSize)).toEqual(["4 B", "1 KB", "18.8 KB", "512 KB", "2 MB"]);
});
