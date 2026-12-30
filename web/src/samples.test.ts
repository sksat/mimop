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
        samples: [sample, {...sample, components: [""]}, {...sample, scenario:"../bad.ts"}, { ...sample, file: "../bad.elf" },
          ...["", "   ", null, 1, "Apache-2.0"].map(license => ({ ...sample, license }))],
      }),
    }));
    const { getSamplesForBoard } = await import("./samples");
    expect(await getSamplesForBoard("pico")).toEqual([sample, { ...sample, license: "Apache-2.0" }]);
    expect(await getSamplesForBoard("arduino-uno")).toEqual([]);
    expect(fetch).toHaveBeenCalledTimes(1);
  });
  it("rejects a layout that does not place each component", async () => {
    const components = { ...sample, components: ["button,pin=GP2,name=A"] };
    const good = { ...components, layout: { view: "components", at: [[0, 20]] } };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true,
      json: async () => ({ version: 1, samples: [good, ...[null, {}, { at: [] }, { at: [[0]] }, { at: [[0, "1"]] }, { view: "x", at: [[0, 0]] }]
        .map(layout => ({ ...components, layout }))] }),
    }));
    const { getSamplesForBoard, componentsLayout } = await import("./samples");
    expect(await getSamplesForBoard("pico")).toEqual([good]);
    expect(componentsLayout(good as Sample)).toEqual({ id: "blink", view: "components", at: { "button,pin=GP2,name=A": { x: 0, y: 20 } } });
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
  it("has the browser check the ELF digest", async () => {
    const fetch = vi.fn().mockResolvedValue({ ok: true, arrayBuffer: async () => new Uint8Array([1, 2]).buffer });
    vi.stubGlobal("fetch", fetch);
    const { loadSample } = await import("./samples");
    expect(await loadSample(sample)).toEqual(new Uint8Array([1, 2]));
    expect(fetch).toHaveBeenCalledWith(expect.stringMatching(/blink\.elf$/), {
      integrity: `sha256-${"/".repeat(42)}8=`,
    });
    fetch.mockRejectedValue(new TypeError("Failed to fetch"));
    await expect(loadSample(sample)).rejects.toThrow(/differs from the sample list/);
  });
});
