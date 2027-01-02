import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Sample } from "../samples";
import { getSamplesForBoard, loadSample } from "../samples";
import { useSampleLoader } from "./useSampleLoader";

vi.mock("../samples", async (original) => ({
  ...await original<typeof import("../samples")>(),
  getSamplesForBoard: vi.fn(),
  loadSample: vi.fn(),
}));

const sample: Sample = {
  id: "blink",
  boards: ["pico"],
  title: "Blink",
  description: "Toggles LED",
  file: "blink.elf",
  size: 2,
  sha256: "abc",
  license: "MPL-2.0",
  source: ["blink.s"],
};

const callbacks = {
  beginSampleLoad: vi.fn(() => true),
  failSampleLoad: vi.fn(),
  loadElf: vi.fn(),
  loadProject: vi.fn(),
  retryLoad: vi.fn(),
};

describe("useSampleLoader", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(getSamplesForBoard).mockResolvedValue([sample]);
  });

  it("marks the pending sample without replacing the share source on failure", async () => {
    const { result } = renderHook(() => useSampleLoader("pico", callbacks));
    await waitFor(() => expect(result.current.samples).toEqual([sample]));
    act(() => result.current.rememberAttachedSample(sample));
    let fail!: (error: Error) => void;
    vi.mocked(loadSample).mockReturnValueOnce(new Promise((_, reject) => { fail = reject; }));
    let pending!: Promise<boolean>;
    act(() => { pending = result.current.loadSelectedSample({ ...sample, id: "next" }); });
    expect(result.current.pendingSampleId).toBe("next");
    expect(result.current.source).toEqual({ kind: "sample", sample });
    await act(async () => { fail(new Error("offline")); await pending; });
    expect(result.current.pendingSampleId).toBeUndefined();
    expect(result.current.source).toEqual({ kind: "sample", sample });
  });

  it("retries the failed sample and clears it after a file load", async () => {
    vi.mocked(loadSample)
      .mockRejectedValueOnce(new Error("network error"))
      .mockResolvedValueOnce(new Uint8Array([1, 2]));
    const { result } = renderHook(() => useSampleLoader("pico", callbacks));
    await waitFor(() => expect(result.current.samples).toEqual([sample]));

    await act(async () => result.current.loadSelectedSample(sample));
    expect(callbacks.failSampleLoad).toHaveBeenCalledWith(
      "blink.elf",
      "Blink",
      "network error",
    );
    await act(async () => result.current.retry());
    expect(callbacks.loadProject).toHaveBeenCalledWith(
      new Uint8Array([1, 2]),
      "blink.elf", [], undefined, undefined,
    );

    act(() => result.current.loadFile(new Uint8Array([3]), "manual.elf"));
    act(() => result.current.retry());
    expect(callbacks.retryLoad).toHaveBeenCalledOnce();
  });
});

it("keeps sample and user wiring and positions when changing firmware", async () => {
  vi.mocked(loadSample).mockResolvedValue(new Uint8Array([1]));
  const { result, rerender } = renderHook(({ components }) => useSampleLoader("pico", { ...callbacks, components }), {
    initialProps: { components: ["24c02,scl=GP1,sda=GP0"] },
  });
  const open = async (next: Sample) => {
    callbacks.loadProject.mockClear();
    await act(async () => { await result.current.loadSelectedSample(next); });
    return callbacks.loadProject.mock.calls[0][2];
  };
  expect(await open(sample)).toEqual(["24c02,scl=GP1,sda=GP0"]);
  const wired = { ...sample, components: ["st7789,sck=GP18"] };
  expect(await open(wired)).toEqual(wired.components);
  rerender({ components: [...wired.components, "w25q16,cs=GP5"] });
  const layout = result.current.arrangement;
  expect(await open(sample)).toEqual([...wired.components, "w25q16,cs=GP5"]);
  expect(result.current.arrangement).toBe(layout);
  act(()=>result.current.loadFile(new Uint8Array(), "new.elf"));
  expect(result.current.arrangement).toBe(layout);
});

describe("shared firmware source", () => {
  it("keeps moves made while a shared project loads", async () => {
    const project = { ...sample, at: { board: { x: 0, y: 0 } } } as Sample;
    vi.mocked(getSamplesForBoard).mockResolvedValue([project]);
    let load!: (bytes: Uint8Array) => void;
    vi.mocked(loadSample).mockReturnValueOnce(new Promise(resolve => { load = resolve; }));
    const layout = { at: { board: { x: 0, y: 0 } }, moves: { board: { x: 5, y: 0 } } };
    const { result } = renderHook(() => useSampleLoader("pico", callbacks, undefined, layout));
    let pending!: Promise<unknown>;
    await act(async () => { pending = result.current.loadSampleById("blink"); });
    act(() => result.current.arrangement.reset());
    await act(async () => { load(new Uint8Array([1])); await pending; });
    expect(result.current.arrangement.moves.size).toBe(0);
  });
  it("loads an id from the manifest even before samples state updates", async () => {
    vi.mocked(getSamplesForBoard).mockResolvedValue([sample]);
    vi.mocked(loadSample).mockResolvedValue(new Uint8Array([1, 2]));
    const { result } = renderHook(() => useSampleLoader("pico", callbacks));
    let found: Sample | false = false;
    await act(async () => { found = await result.current.loadSampleById("blink"); });
    expect(found).toEqual(sample);
    expect(result.current.source).toEqual({ kind: "sample", sample, bytes: new Uint8Array([1, 2]) });
    expect(await result.current.loadSampleById("absent")).toBe(false);
  });
  it("keeps the previous source when a sample fetch fails", async () => {
    vi.mocked(loadSample).mockRejectedValue(new Error("offline"));
    const { result } = renderHook(() => useSampleLoader("pico", callbacks));
    act(() => result.current.loadFile(new Uint8Array([1]), "manual.elf"));
    await act(async () => {
      await result.current.loadSelectedSample(sample);
    });
    expect(callbacks.failSampleLoad).toHaveBeenCalled();
    expect(result.current.source).toEqual({
      kind: "file", name: "manual.elf", bytes: new Uint8Array([1]),
    });
  });
  it("tracks files and clears source on load failure", async () => {
    const { result, rerender } = renderHook(
      ({ loadError }) => useSampleLoader("pico", { ...callbacks, loadError }),
      { initialProps: { loadError: null as string | null } },
    );
    act(() => result.current.loadFile(new Uint8Array([1]), "manual.elf"));
    expect(result.current.source).toEqual({ kind: "file", name: "manual.elf", bytes: new Uint8Array([1]) });
    act(() => rerender({ loadError: "failed" }));
    expect(result.current.source).toBeNull();
  });
});
