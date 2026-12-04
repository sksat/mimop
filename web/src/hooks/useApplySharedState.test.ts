import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Sample } from "../samples";
import type { SharedState } from "../share/link";
import { useApplySharedState } from "./useApplySharedState";

const sample: Sample = {
  id: "blink", file: "blink.elf", title: "Blink", boards: ["pico"],
  description: "", size: 1, sha256: "", license: "MPL-2.0", source: [],
};
const state: SharedState = { v: 1, board: "pico", speed: 0.5 };

function setup(initialReady = true, shared: SharedState = state) {
  const setTargetSpeed = vi.fn();
  const loadFile = vi.fn();
  const loadSampleById = vi.fn().mockResolvedValue(sample);
  const emu = { wasmReady: initialReady, setTargetSpeed };
  const loader = { loadFile, loadSampleById };
  const hook = renderHook(({ ready }) => useApplySharedState(
    shared, { ...emu, wasmReady: ready }, loader,
  ), { initialProps: { ready: initialReady } });
  return { ...hook, setTargetSpeed, loadFile, loadSampleById };
}

describe("useApplySharedState", () => {
  it("waits for wasm, then applies speed only once across rerenders", async () => {
    const hook = setup(false);
    expect(hook.setTargetSpeed).not.toHaveBeenCalled();
    act(() => hook.rerender({ ready: true }));
    expect(hook.setTargetSpeed).toHaveBeenCalledExactlyOnceWith(0.5);
    act(() => hook.rerender({ ready: true }));
    expect(hook.setTargetSpeed).toHaveBeenCalledOnce();
    expect(hook.result.current.notice?.kind).toBe("info");
  });

  it("loads embedded ELF and shows an info notice", () => {
    const bytes = new Uint8Array([0x7f, 0x45, 0x4c, 0x46]);
    const hook = setup(true, {
      v: 1, board: "pico", elf: { name: "demo.elf", bytes },
    });
    expect(hook.loadFile).toHaveBeenCalledExactlyOnceWith(bytes, "demo.elf");
    expect(hook.result.current.notice).toMatchObject({ kind: "info" });
    expect(hook.result.current.notice?.message).toContain("demo.elf");
  });

  it("loads a sample by id and reports the title", async () => {
    const hook = setup(true, { v: 1, board: "pico", sample: "blink" });
    await waitFor(() => expect(hook.result.current.notice?.message).toContain('sample "Blink"'));
    expect(hook.loadSampleById).toHaveBeenCalledExactlyOnceWith("blink");
  });

  it("shows the sample notice when loader identities change mid-load", async () => {
    let finish: (value: typeof sample) => void = () => {};
    const pending = new Promise<typeof sample>((resolve) => {
      finish = resolve;
    });
    const shared: SharedState = { v: 1, board: "pico", sample: "blink" };
    const emu = { wasmReady: true, setTargetSpeed: vi.fn() };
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
});
