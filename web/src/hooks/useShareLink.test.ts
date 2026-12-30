import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Sample } from "../samples";
import type { Board } from "../wasm";
import { decodeShareFragment } from "../share/link";
import { stateEnvelope } from "../share/stateEnvelopeFixture";
import { useShareLink, type FirmwareSource } from "./useShareLink";

const elf = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 2]);
const sample: Sample = {
  id: "blink", file: "blink.elf", title: "Blink", boards: ["pico"],
  description: "", size: 1, sha256: "", license: "MPL-2.0", source: [],
};
const writeText = vi.fn().mockResolvedValue(undefined);

function setup(source: FirmwareSource = null, loaded = true,
  fileName: string | null = null, targetSpeed: 0.5 | "unlimited" = "unlimited", scenarioSource = "", scenarioTouched = true) {
  return renderHook(() => useShareLink({
    board: "pico", source, loaded, fileName, targetSpeed, scenarioSource, scenarioTouched,
  }));
}

async function copiedState() {
  const url = writeText.mock.lastCall?.[0] as string;
  return decodeShareFragment(new URL(url).hash);
}

beforeEach(() => {
  writeText.mockReset().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", {
    configurable: true, value: { writeText },
  });
});

describe("useShareLink", () => {
  it("requests codec 1 for a v2 link and describes the saved tick", async () => {
    const bytes = (await import("../share/stateEnvelopeFixture")).stateEnvelope();
    const saveState = vi.fn().mockResolvedValue({ bytes, tick: 2000000 });
    const hook = renderHook(() => useShareLink({ board: "pico", source: null, loaded: true, fileName: null,
      targetSpeed: "unlimited", scenarioSource: "", scenarioTouched: false, saveState }));
    act(() => hook.result.current.setIncludeState(true));
    await act(async () => hook.result.current.share());
    expect(saveState).toHaveBeenCalledExactlyOnceWith(false);
    expect(await copiedState()).toMatchObject({ v: 2, state: bytes });
    expect(hook.result.current.status).toMatchObject({ description: expect.stringContaining("snapshot at tick 2,000,000") });
  });
  it("drops the state choice while sharing state is unavailable", async () => {
    const saveState = vi.fn();
    const hook = renderHook(({ loaded }) => useShareLink({ board: "pico", source: null, loaded, fileName: null,
      targetSpeed: "unlimited", scenarioSource: "", scenarioTouched: false, saveState }), { initialProps: { loaded: true } });
    act(() => hook.result.current.setIncludeState(true));
    hook.rerender({ loaded: false });
    expect(hook.result.current.includeState).toBe(false);
    await act(async () => hook.result.current.share());
    expect(saveState).not.toHaveBeenCalled();
    expect(await copiedState()).toMatchObject({ v: 1 });
  });
  it("drops the state when state and scenario together overflow the fragment", async () => {
    let seed = 0x12345678;
    const next = () => { seed ^= seed << 13; seed ^= seed >>> 17; seed ^= seed << 5; return seed >>> 0; };
    const payload = Uint8Array.from({ length: 29_000 }, () => (next() >>> 16) & 255);
    const scenarioSource = Array.from({ length: 16_000 }, () => String.fromCharCode(97 + ((next() >>> 16) % 26))).join("");
    const bytes = (await import("../share/stateEnvelopeFixture")).stateEnvelope("rp-pico", 1, payload);
    const saveState = vi.fn().mockResolvedValue({ bytes, tick: 5 });
    const hook = renderHook(() => useShareLink({ board: "pico", source: null, loaded: true, fileName: null,
      targetSpeed: "unlimited", scenarioSource, scenarioTouched: true, saveState }));
    act(() => hook.result.current.setIncludeState(true));
    await act(async () => hook.result.current.share());
    expect(hook.result.current.status).toMatchObject({ kind: "too-large", field: "fragment", drop: "state" });
    await act(async () => hook.result.current.shareWithoutDropped());
    expect(await copiedState()).toMatchObject({ v: 1, scn: scenarioSource });
  });
  it("includes applied analog inputs only with firmware", async () => {
    const source: FirmwareSource = { kind: "sample", sample };
    const analog = new Map([[0, 1650]]);
    const hook = renderHook(() => useShareLink({ board: "pico", source, loaded: true,
      fileName: "blink.elf", targetSpeed: "unlimited", scenarioSource: "", scenarioTouched: false, analog }));
    await act(async () => hook.result.current.share());
    expect((await copiedState()).adc).toEqual([{ channel: 0, millivolts: 1650 }]);
    expect(hook.result.current.status).toMatchObject({ description: expect.stringContaining(", analog inputs") });
    await act(async () => hook.result.current.shareWithoutFirmware());
    expect((await copiedState()).adc).toBeUndefined();
  });
  it("excludes an untouched stored draft", async () => {
    const hook = setup(null, true, null, "unlimited", "old draft", false);
    expect(hook.result.current.includeScenario).toBe(false);
    await act(async () => hook.result.current.share());
    expect((await copiedState()).scn).toBeUndefined();
  });
  it("uses each board's touched state for the default", () => {
    const hook = renderHook(({ board, scenarioTouched }: { board: Board; scenarioTouched: boolean }) => useShareLink({
      board, source: null, loaded: false, fileName: null, targetSpeed: "unlimited",
      scenarioSource: "saved", scenarioTouched,
    }), { initialProps: { board: "pico" as Board, scenarioTouched: true } });
    expect(hook.result.current.includeScenario).toBe(true);
    hook.rerender({ board: "arduino-uno", scenarioTouched: false });
    expect(hook.result.current.includeScenario).toBe(false);
  });
  it("includes scenario by default and allows omitting it", async () => {
    const hook = setup(null, true, null, "unlimited", "// shared 🌸");
    expect(hook.result.current.hasScenario).toBe(true);
    expect(hook.result.current.includeScenario).toBe(true);
    await act(async () => hook.result.current.share());
    expect((await copiedState()).scn).toBe("// shared 🌸");
    act(() => hook.result.current.setIncludeScenario(false));
    await act(async () => hook.result.current.share());
    expect((await copiedState()).scn).toBeUndefined();
  });

  it("reports oversized scenario and can copy without it", async () => {
    const hook = setup(null, true, null, "unlimited", "a".repeat(64 * 1024 + 1));
    await act(async () => hook.result.current.share());
    expect(hook.result.current.status).toMatchObject({ kind: "too-large", field: "scenario", limit: "raw" });
    await act(async () => hook.result.current.shareWithoutScenario());
    expect((await copiedState()).scn).toBeUndefined();
  });
  it("includes unlimited speed and a selected speed", async () => {
    const first = setup();
    await act(async () => first.result.current.share());
    expect(await copiedState()).toEqual({ v: 1, board: "pico", speed: "unlimited", ignored: [] });
    first.unmount();
    const second = setup(null, true, null, 0.5);
    await act(async () => second.result.current.share());
    expect((await copiedState()).speed).toBe(0.5);
  });

  it("includes a loaded sample only while its name matches", async () => {
    const source: FirmwareSource = { kind: "sample", sample };
    for (const [loaded, name, expected] of [
      [true, "blink.elf", "blink"],
      [false, "blink.elf", undefined],
      [true, "other.elf", undefined],
    ] as const) {
      const hook = setup(source, loaded, name);
      await act(async () => hook.result.current.share());
      expect((await copiedState()).sample).toBe(expected);
      hook.unmount();
    }
  });

  it("embeds a loaded ELF and omits it when the source name differs", async () => {
    const source: FirmwareSource = { kind: "file", name: "demo.elf", bytes: elf };
    const first = setup(source, true, "demo.elf");
    await act(async () => first.result.current.share());
    expect((await copiedState()).elf).toEqual({ name: "demo.elf", bytes: elf });
    first.unmount();
    const second = setup(source, true, "other.elf");
    await act(async () => second.result.current.share());
    expect((await copiedState()).elf).toBeUndefined();
  });

  it("reports oversized firmware and offers a board-only link", async () => {
    const bytes = new Uint8Array(40000);
    bytes.set(elf);
    let seed = 1;
    for (let i = elf.length; i < bytes.length; i++) {
      seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
      bytes[i] = seed >>> 24;
    }
    const hook = setup({ kind: "file", name: "big.elf", bytes }, true, "big.elf");
    await act(async () => hook.result.current.share());
    expect(hook.result.current.status).toMatchObject({ kind: "too-large", limit: "encoded", sizeBytes: expect.any(Number) });
    await act(async () => hook.result.current.shareWithoutFirmware());
    expect(await copiedState()).toEqual({ v: 1, board: "pico", speed: "unlimited", ignored: [] });
  });

  it("removes a sample from a link without firmware", async () => {
    const hook = setup({ kind: "sample", sample }, true, "blink.elf");
    await act(async () => hook.result.current.shareWithoutFirmware());
    expect(await copiedState()).toEqual({ v: 1, board: "pico", speed: "unlimited", ignored: [] });
  });

  it.each(["missing", "rejecting"])("reports %s clipboard with the URL", async (mode) => {
    if (mode === "missing") {
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
    } else {
      writeText.mockRejectedValue(new Error("denied"));
    }
    const hook = setup();
    await act(async () => hook.result.current.share());
    expect(hook.result.current.status).toMatchObject({
      kind: "copy-failed", url: expect.stringContaining("#v=1&board=pico"),
    });
  });

  it("describes the copied content and clears stale status when firmware changes", async () => {
    const source: FirmwareSource = { kind: "sample", sample };
    const initial = { board: "pico" as const, source, loaded: true, fileName: "blink.elf", targetSpeed: 0.5, scenarioSource: "" };
    const hook = renderHook(({ fileName }) => useShareLink({ ...initial, fileName, scenarioTouched: false }),
      { initialProps: { fileName: "blink.elf" } });
    await act(async () => hook.result.current.share());
    expect(hook.result.current.status).toMatchObject({
      kind: "copied", description: "Raspberry Pi Pico, sample Blink, speed 0.5x",
    });
    hook.rerender({ fileName: "other.elf" });
    expect(hook.result.current.status.kind).toBe("idle");
  });

  it("clears copied status before announcing the same link again", async () => {
    const hook = setup();
    await act(async () => hook.result.current.share());
    const statuses: string[] = [];
    await act(async () => {
      const pending = hook.result.current.share();
      statuses.push(hook.result.current.status.kind);
      await pending;
    });
    expect(statuses).toEqual(["idle"]);
    expect(hook.result.current.status.kind).toBe("copied");
  });
});

{
const rom = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const base = { board: "pico" as const, source: null, loaded: false, fileName: null, targetSpeed: "unlimited" as const, scenarioSource: "", scenarioTouched: false };

describe("useShareLink boot settings", () => {
  it("keeps default boot settings on v1", async () => {
    const { result } = renderHook(() => useShareLink({ ...base, bootConfig: { mmio: "strict", components: [], bootRom: null } }));
    await act(async () => { await result.current.shareWithoutFirmware(); });
    expect(result.current.status).toMatchObject({ url: expect.stringContaining("v=1") });
  });
  it("uses v1 defaults, v3 settings, and v2 for saved state", async () => {
    const { result, rerender } = renderHook(({ loaded, withRom }) => useShareLink({ ...base, loaded, fileName: loaded ? "firmware.elf" : null, bootConfig: { mmio: "lenient", components: [], bootRom: withRom ? rom : null }, liveBoot: { mode: "rom-flash", mmio: "lenient", ...rom }, saveState: async () => ({ bytes: stateEnvelope(), tick: 1 }) }), { initialProps: { loaded: false, withRom: false } });
    await act(async () => { await result.current.shareWithoutFirmware(); });
    expect(result.current.status).toMatchObject({ url: expect.stringContaining("v=3") });
    expect(result.current.status).toMatchObject({ url: expect.stringContaining("mmio=lenient") });
    rerender({ loaded: false, withRom: true });
    await act(async () => { await result.current.shareWithoutFirmware(); });
    expect(result.current.status).toMatchObject({ url: expect.stringContaining(`boot=rom&rom=${rom.sha256}`) });
    rerender({ loaded: true, withRom: true });
    act(() => result.current.setIncludeState(true));
    await act(async () => { await result.current.shareWithoutFirmware(); });
    expect(result.current.status).toMatchObject({ url: expect.stringContaining("v=2") });
    expect(result.current.status).not.toMatchObject({ url: expect.stringContaining("mmio=") });
  });
  it("shares the live settings while firmware is loaded", async () => {
    const opts = { ...base, loaded: true, fileName: "firmware.elf", bootConfig: { mmio: "lenient" as const, components: [], bootRom: rom }, liveBoot: { mode: "direct" as const, mmio: "strict" as const } };
    const { result } = renderHook(() => useShareLink(opts));
    await act(async () => { await result.current.shareWithoutFirmware(); });
    await waitFor(() => expect(result.current.status).toMatchObject({ url: expect.stringContaining("v=1") }));
    expect(result.current.status).not.toMatchObject({ url: expect.stringContaining("rom=") });
  });
});

it.each([{ kind: "file", name: sample.file, bytes: elf }, { kind: "sample", sample }] as const)("shares $kind wiring only outside state links", async source => {
  const board = "nucleo-f411re";
  const components = ["24c02@0x50,scl=PB8,sda=PB9"];
  const { result } = renderHook(() => useShareLink({ ...base, board, source, loaded: true, fileName: sample.file,
    bootConfig: { mmio: "strict", bootRom: null, components }, liveBoot: { mode: "direct", mmio: "strict" },
    saveState: async () => ({ bytes: stateEnvelope(board), tick: 1 }) }));
  await act(async () => result.current.share());
  expect(await copiedState()).toMatchObject({ v: 3, components });
  act(() => result.current.setIncludeState(true));
  await act(async () => result.current.share());
  expect(await copiedState()).toMatchObject({ v: 2, ignored: [] });
  expect(writeText.mock.lastCall?.[0]).not.toContain("component=");
});
}
