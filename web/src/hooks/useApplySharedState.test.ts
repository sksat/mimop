import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Sample } from "../samples";
import type { SharedState } from "../share/link";
import { useApplySharedState } from "./useApplySharedState";
import { RequiredBootRomError } from "../boot/requiredRom";
import { stateEnvelope } from "../share/stateEnvelopeFixture";

const sample: Sample = {
  id: "blink", file: "blink.elf", title: "Blink", boards: ["pico"],
  description: "", size: 1, sha256: "", license: "MPL-2.0", source: [],
};
const state: SharedState = { v: 1, board: "pico", speed: 0.5 };

function setup(initialReady = true, shared: SharedState = state) {
  const setTargetSpeed = vi.fn();
  const loadFile = vi.fn();
  const loadSampleById = vi.fn().mockResolvedValue(sample);
  const run = vi.fn();
  const runScenario = vi.fn();
  const emu = { wasmReady: initialReady, loaded: false, fileName: null as string | null,
    loadError: null as string | null, sampleError: null as string | null,
    uiState: "no-firmware", setTargetSpeed, run, runScenario };
  const loader = { loadFile, loadSampleById };
  const hook = renderHook(({ ready }) => useApplySharedState(
    shared, { ...emu, wasmReady: ready }, loader,
  ), { initialProps: { ready: initialReady } });
  return { ...hook, emu, setTargetSpeed, loadFile, loadSampleById };
}

describe("useApplySharedState", () => {
  it("fetches sample bytes for a v2 restore without loading the firmware first", async () => {
    const bytes = new Uint8Array([1]);
    const restoreState = vi.fn().mockResolvedValue({ firmware: "blink.elf", tick: 2000000 });
    const loadFile = vi.fn();
    const loadSampleById = vi.fn();
    const fetchSampleById = vi.fn().mockResolvedValue({ sample, bytes });
    const shared: SharedState = { v: 2, board: "pico", state: new Uint8Array([9]), sample: "blink" };
    const emu = { wasmReady: true, loaded: false, fileName: null, loadError: null, sampleError: null,
      uiState: "no-firmware", setTargetSpeed: vi.fn(), restoreState };
    const hook = renderHook(() => useApplySharedState(shared, emu, { loadFile, loadSampleById, fetchSampleById }));
    await waitFor(() => expect(restoreState).toHaveBeenCalledWith(shared.state, { name: "blink.elf", bytes }));
    expect(loadFile).not.toHaveBeenCalled();
    expect(loadSampleById).not.toHaveBeenCalled();
    await waitFor(() => expect(hook.result.current.notice?.message).toContain("snapshot at tick 2,000,000"));
    expect(hook.result.current.notice?.message).toContain('sample "Blink" attached');
  });
  it("restores state when sample fetching fails and explains missing attachment", async () => {
    const restoreState = vi.fn().mockResolvedValue({ firmware: null, tick: 42 });
    const shared: SharedState = { v: 2, board: "pico", state: new Uint8Array([9]), sample: "blink" };
    const emu = { wasmReady: true, loaded: false, fileName: null, loadError: null, sampleError: null,
      uiState: "no-firmware", setTargetSpeed: vi.fn(), restoreState };
    const hook = renderHook(() => useApplySharedState(shared, emu, { loadFile: vi.fn(), loadSampleById: vi.fn(), fetchSampleById: vi.fn().mockRejectedValue(Error("offline")) }));
    await waitFor(() => expect(restoreState).toHaveBeenCalledWith(shared.state, undefined));
    await waitFor(() => expect(hook.result.current.notice?.message).toContain("Reset and scenario runs need loading firmware"));
    expect(hook.result.current.notice?.message).toContain("offline");
  });
  it("shows a failed v2 restore in one shared-link notice", async () => {
    const restoreState = vi.fn().mockRejectedValue(Error("corrupt state"));
    const shared: SharedState = { v: 2, board: "pico", state: new Uint8Array([9]) };
    const emu = { wasmReady: true, loaded: false, fileName: null, loadError: null, sampleError: null,
      uiState: "no-firmware", setTargetSpeed: vi.fn(), restoreState };
    const hook = renderHook(() => useApplySharedState(shared, emu, { loadFile: vi.fn(), loadSampleById: vi.fn() }));
    await waitFor(() => expect(hook.result.current.notice).toEqual({ kind: "error", message: "corrupt state" }));
  });
  it("applies supported analog inputs once after the shared firmware loads", async () => {
    const sendBoardInput = vi.fn();
    const emu = { wasmReady: true, loaded: false, fileName: null as string | null, loadError: null, sampleError: null,
      recording: { analog: {} as Record<number, number> },
      uiState: "no-firmware", setTargetSpeed: vi.fn(), sendBoardInput,
      inputCaps: { gpioDriveLo: 0, gpioDriveHi: 0, buttons: [], adcChannels: 1, uartPorts: 0, ethernet: false, reset: true } };
    const loader = { loadFile: vi.fn(), loadSampleById: vi.fn() };
    const hook = renderHook(() => useApplySharedState({ v: 1, board: "pico", elf: { name: "x.elf", bytes: new Uint8Array() },
      adc: [{ channel: 0, millivolts: 4000 }, { channel: 5, millivolts: 500 }] }, emu, loader));
    expect(sendBoardInput).not.toHaveBeenCalled();
    emu.loaded = true;
    emu.fileName = "x.elf";
    hook.rerender();
    await waitFor(() => expect(sendBoardInput).toHaveBeenCalledExactlyOnceWith({ kind: "adc", channel: 0, millivolts: 3300 }));
    await waitFor(() => expect(hook.result.current.notice?.kind).toBe("info"));
    expect(hook.result.current.notice?.message).not.toContain("Analog inputs applied");
    emu.recording.analog = { 0: 3300 };
    hook.rerender();
    expect(hook.result.current.notice?.message).toContain("Analog inputs applied: ADC0 (GP26) 3.300 V (clamped to board ADC reference).");
    expect(hook.result.current.notice?.message).toContain("ADC5 is not available");
    hook.rerender();
    expect(sendBoardInput).toHaveBeenCalledTimes(1);
  });
  it("applies Nucleo ADC1 share values at the 3.3 V reference", async () => {
    const sendBoardInput = vi.fn();
    const emu = { wasmReady: true, loaded: true, fileName: "nucleo.elf", loadError: null, sampleError: null,
      recording: { analog: {} as Record<number, number> },
      uiState: "ready", setTargetSpeed: vi.fn(), sendBoardInput,
      inputCaps: { gpioDriveLo: 0, gpioDriveHi: 0, buttons: [], adcChannels: 0xffff, uartPorts: 1, ethernet: false, reset: true } };
    const loader = { loadFile: vi.fn(), loadSampleById: vi.fn() };
    const hook = renderHook(() => useApplySharedState({ v: 1, board: "nucleo-f411re", elf: { name: "nucleo.elf", bytes: new Uint8Array() },
      adc: [{ channel: 11, millivolts: 4000 }, { channel: 15, millivolts: 500 }] }, emu, loader));
    await waitFor(() => expect(sendBoardInput.mock.calls).toEqual([
      [{ kind: "adc", channel: 11, millivolts: 3300 }],
      [{ kind: "adc", channel: 15, millivolts: 500 }],
    ]));
    emu.recording.analog = { 11: 3300, 15: 500 };
    hook.rerender();
    await waitFor(() => expect(hook.result.current.notice?.message).toContain("A4 (PC1) 3.300 V (clamped to board ADC reference)"));
    expect(hook.result.current.notice?.message).toContain("ADC1_IN15 (PC5) 0.500 V");
  });
  it("applies scenario source without starting either runner", async () => {
    const setScenarioSource = vi.fn();
    const emu = { wasmReady: true, loaded: false, fileName: null, loadError: null,
      sampleError: null, uiState: "no-firmware", setTargetSpeed: vi.fn(), run: vi.fn(), runScenario: vi.fn() };
    const loader = { loadFile: vi.fn(), loadSampleById: vi.fn() };
    renderHook(() => useApplySharedState({ v: 1, board: "pico", scn: "// shared" }, emu, loader, setScenarioSource));
    expect(setScenarioSource).toHaveBeenCalledExactlyOnceWith("// shared");
    expect(emu.run).not.toHaveBeenCalled();
    expect(emu.runScenario).not.toHaveBeenCalled();
  });
  it("waits for wasm, then applies speed only once across rerenders", async () => {
    const hook = setup(false);
    expect(hook.setTargetSpeed).not.toHaveBeenCalled();
    act(() => hook.rerender({ ready: true }));
    expect(hook.setTargetSpeed).toHaveBeenCalledExactlyOnceWith(0.5);
    act(() => hook.rerender({ ready: true }));
    expect(hook.setTargetSpeed).toHaveBeenCalledOnce();
    await waitFor(() => expect(hook.result.current.notice?.kind).toBe("info"));
  });

  it("waits for worker confirmation before showing embedded ELF success", async () => {
    const bytes = new Uint8Array([0x7f, 0x45, 0x4c, 0x46]);
    const hook = setup(true, {
      v: 1, board: "pico", elf: { name: "demo.elf", bytes },
    });
    expect(hook.loadFile).toHaveBeenCalledExactlyOnceWith(bytes, "demo.elf", undefined);
    expect(hook.result.current.notice).toBeNull();
    hook.emu.loaded = true;
    hook.emu.fileName = "demo.elf";
    hook.rerender({ ready: true });
    await waitFor(() => expect(hook.result.current.notice).toMatchObject({ kind: "info" }));
    expect(hook.result.current.notice?.message).toContain("demo.elf");
  });

  it("shows a shared ELF load error instead of success", async () => {
    const hook = setup(true, { v: 1, board: "pico", elf: {
      name: "demo.elf", bytes: new Uint8Array([0x7f, 0x45, 0x4c, 0x46]),
    } });
    hook.emu.loadError = "Could not load demo.elf: bad image.";
    hook.rerender({ ready: true });
    await waitFor(() => expect(hook.result.current.notice).toEqual({ kind: "error", message: hook.emu.loadError }));
  });

  it("loads a sample by id and reports the title", async () => {
    const hook = setup(true, { v: 1, board: "pico", sample: "blink", ignored: ["scenario"] });
    await waitFor(() => expect(hook.loadSampleById).toHaveBeenCalledOnce());
    expect(hook.result.current.notice).toBeNull();
    hook.emu.loaded = true;
    hook.emu.fileName = "blink.elf";
    hook.rerender({ ready: true });
    await waitFor(() => expect(hook.result.current.notice?.message).toContain('sample "Blink"'));
    expect(hook.result.current.notice?.message).toContain("cannot use (scenario); it was ignored.");
    expect(hook.loadSampleById).toHaveBeenCalledExactlyOnceWith("blink");
  });

  it("shows the sample notice when loader identities change mid-load", async () => {
    let finish: (value: typeof sample) => void = () => {};
    const pending = new Promise<typeof sample>((resolve) => {
      finish = resolve;
    });
    const shared: SharedState = { v: 1, board: "pico", sample: "blink" };
    const emu = { wasmReady: true, loaded: true, fileName: "blink.elf",
      loadError: null, sampleError: null, uiState: "ready", setTargetSpeed: vi.fn() };
    const first = { loadFile: vi.fn(), loadSampleById: vi.fn(() => pending) };
    const hook = renderHook(
      ({ loader }) => useApplySharedState(shared, emu, loader),
      { initialProps: { loader: first } },
    );
    hook.rerender({
      loader: { loadFile: vi.fn(), loadSampleById: vi.fn(() => pending) },
    });
    await act(async () => finish(sample));
    expect(hook.result.current.notice?.message).toContain('sample "Blink"');
    expect(first.loadSampleById).toHaveBeenCalledOnce();
  });

  it("reports a missing sample", async () => {
    const hook = setup(false, { v: 1, board: "pico", sample: "missing" });
    hook.loadSampleById.mockResolvedValue(false);
    act(() => hook.rerender({ ready: true }));
    await waitFor(() => expect(hook.result.current.notice).toMatchObject({ kind: "error" }));
    expect(hook.result.current.notice?.message).toContain("not available");
  });

  it("reports loader errors", async () => {
    const hook = setup(false, { v: 1, board: "pico", sample: "blink" });
    hook.loadSampleById.mockRejectedValue(new Error("load failed"));
    act(() => hook.rerender({ ready: true }));
    await waitFor(() => expect(hook.result.current.notice?.message).toBe("load failed"));
    expect(hook.result.current.notice?.kind).toBe("error");
  });

  it("reports sample failure and ignored fields", async () => {
    const hook = setup(true, { v: 1, board: "pico", sample: "blink", ignored: ["scenario"] });
    await waitFor(() => expect(hook.loadSampleById).toHaveBeenCalledOnce());
    hook.emu.sampleError = "Could not load sample Blink.";
    hook.rerender({ ready: true });
    expect(hook.result.current.notice?.kind).toBe("error");
    expect(hook.result.current.notice?.message).toContain("Could not load sample Blink.");
  });
});

{
const sha = "a".repeat(64);
const rom = { soc: "rp2040" as const, sha256: sha, known: null, version: 3, stepping: "B2" };
const state = { v: 2 as const, board: "pico" as const, state: stateEnvelope() };
const loader = { loadSampleById: vi.fn(), loadFile: vi.fn() };

describe("useApplySharedState ROM restore", () => {
  it("waits for the full matching SHA and retries the restore", async () => {
    const restoreState = vi.fn().mockRejectedValueOnce(new RequiredBootRomError("Select boot ROM", { sha256: sha, known: null })).mockResolvedValueOnce({ firmware: null, tick: 7 });
    const emu = { wasmReady: true, loaded: false, fileName: null, loadError: null, sampleError: null, uiState: "no-firmware", setTargetSpeed: vi.fn(), restoreState, bootConfig: { mmio: "strict" as const, components: [], bootRom: null as typeof rom | null } };
    const { result, rerender } = renderHook(() => useApplySharedState(state, emu, loader));
    await waitFor(() => expect(result.current.needsRom).toBe(true));
    emu.bootConfig = { mmio: "strict", components: [], bootRom: { ...rom, sha256: "a".repeat(12) + "b".repeat(52) } };
    rerender();
    expect(result.current.notice?.message).toMatch(/does not match/);
    expect(restoreState).toHaveBeenCalledTimes(1);
    emu.bootConfig = { mmio: "strict", components: [], bootRom: rom };
    rerender();
    await waitFor(() => expect(restoreState).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(result.current.needsRom).toBe(false));
  });
});

}
