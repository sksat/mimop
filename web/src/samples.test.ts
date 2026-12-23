import type { Sample } from "./samples";
import { beforeEach, describe, expect, it, vi } from "vitest";

const sample: Sample = {
  id: "blink",
  boards: ["pico"],
  title: "Blink",
  description: "Toggles LED",
  file: "blink.elf",
  size: 2,
  sha256: "f".repeat(64),
  license: "MPL-2.0",
  source: ["blink.s"],
};

describe("samples", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.resetModules();
  });
  it("validates entries and filters by board", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({
        version: 1,
        samples: [sample, { ...sample, file: "../bad.elf" }],
      }),
    }));
    const { getSamplesForBoard } = await import("./samples");
    expect(await getSamplesForBoard("pico")).toEqual([sample]);
    expect(await getSamplesForBoard("arduino-uno")).toEqual([]);
    expect(fetch).toHaveBeenCalledTimes(1);
  });
  it("offers MB1364 samples on both registered boards", async () => {
    const blink = { ...sample, boards: ["nucleo-h743zi2", "nucleo-h753zi"], id: "h743-blink", file: "h743-blink.elf" };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true, json: async () => ({ version: 1, samples: [sample, blink] }),
    }));
    const { getSamplesForBoard } = await import("./samples");
    expect(await getSamplesForBoard("nucleo-h743zi2")).toEqual([blink]);
    expect(await getSamplesForBoard("nucleo-h753zi")).toEqual([blink]);
    expect(await getSamplesForBoard("nucleo-g071rb")).toEqual([]);
  });
  it("exposes manifest failures and retries the next request", async () => {
    vi.stubGlobal("fetch", vi.fn()
      .mockRejectedValueOnce(Error("offline"))
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({ version: 1, samples: [sample] }),
      }));
    const { getSamplesForBoard } = await import("./samples");
    await expect(getSamplesForBoard("pico")).rejects.toThrow("offline");
    expect(await getSamplesForBoard("pico")).toEqual([sample]);
  });
  it("rejects a mismatched ELF digest", async () => {
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true,
      arrayBuffer: async () => new Uint8Array([1, 2]).buffer,
    }));
    const digest = vi.spyOn(crypto.subtle, "digest")
      .mockResolvedValue(new Uint8Array(32).buffer);
    const { loadSample } = await import("./samples");
    await expect(loadSample(sample)).rejects.toThrow(/checksum/i);
    expect(digest).toHaveBeenCalledOnce();
  });
});
