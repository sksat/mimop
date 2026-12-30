import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SharedState } from "../share/link";
import type { BootConfig } from "../boot/bootConfig";
import { useSharedBootGate } from "./useSharedBootGate";

const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const romLink = { v: 3, board: "pico", boot: "rom", rom: info.sha256 } as SharedState;
function setup(link: SharedState, config: BootConfig = { mmio: "strict", components: [], bootRom: null }, rom: { bytes: Uint8Array; info: typeof info } | null = null) {
  const emu = { wasmReady: true, bootConfigReady: true, bootConfig: config, acceptedComponentSpecs: null as { requested: string[]; canonical: string[] } | null, busComponents: { supported: true, componentStatus: [], error: null as string | null, errorFor: null as string[] | null }, setComponents: vi.fn(), setMmioPolicy: vi.fn(), setBootRom: vi.fn(), clearBootRom: vi.fn() };
  const session = { speed: 1, setSpeed: vi.fn(), components: [], mmio: "strict" as const, rom, apply: vi.fn() };
  const hook = renderHook(() => useSharedBootGate(link, emu, session));
  return { ...hook, emu, session };
}

describe("useSharedBootGate", () => {
  it("applies MMIO before opening the v3 gate", () => {
    const link = { v: 3, board: "pico", mmio: "lenient" } as SharedState;
    const { result, rerender, emu } = setup(link);
    expect(result.current.incomingToApply).toBeUndefined();
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("lenient");
    emu.bootConfig = { mmio: "lenient", components: [], bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(link);
  });
  it("keeps ROM links closed without the matching ROM", () => {
    const { result, emu } = setup(romLink);
    expect(result.current.romMissing).toBe(true);
    expect(result.current.requiredRom).toBe(info.sha256);
    expect(result.current.incomingToApply).toBeUndefined();
    expect(emu.setBootRom).not.toHaveBeenCalled();
  });
  it("applies a matching ROM from the session then opens", () => {
    const bytes = new Uint8Array([1]);
    const { result, rerender, emu } = setup(romLink, undefined, { bytes, info });
    expect(emu.setBootRom).toHaveBeenCalledWith(bytes);
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", components: [], bootRom: info };
    rerender();
    expect(result.current.incomingToApply).toBe(romLink);
  });
  it("keeps a mismatching ROM link blocked and reports both hashes", () => {
    const wrong = { ...info, sha256: "b".repeat(64) };
    const { result, emu } = setup(romLink, undefined, { bytes: new Uint8Array(16384), info: wrong });
    expect(result.current.romMissing).toBe(true);
    expect(result.current.mismatch).toBe(wrong.sha256);
    expect(emu.setBootRom).not.toHaveBeenCalled();
  });
  it("boot direct clears the ROM and opens after acknowledgment", () => {
    const { result, rerender, emu } = setup(romLink, { mmio: "strict", components: [], bootRom: { ...info, sha256: "b".repeat(64) } });
    act(() => result.current.bootDirect());
    expect(emu.clearBootRom).toHaveBeenCalledOnce();
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", components: [], bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(romLink);
  });
  it("resets a lenient ROM session to the defaults a v1 link implies", () => {
    const link = { v: 1, board: "pico" } as SharedState;
    const { result, rerender, emu } = setup(link, { mmio: "lenient", components: [], bootRom: info });
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("strict");
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", components: [], bootRom: info };
    rerender();
    expect(emu.clearBootRom).toHaveBeenCalledOnce();
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", components: [], bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(link);
  });
  it("treats a field a v3 link leaves out as its default", () => {
    const { result, rerender, emu } = setup(romLink, { mmio: "lenient", components: [], bootRom: info });
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("strict");
    emu.bootConfig = { mmio: "strict", components: [], bootRom: info };
    rerender();
    expect(result.current.incomingToApply).toBe(romLink);
  });
  it("stays open when the user changes settings after it opened", () => {
    const link = { v: 1, board: "pico" } as SharedState;
    const { result, rerender, emu } = setup(link);
    expect(result.current.incomingToApply).toBe(link);
    emu.bootConfig = { mmio: "lenient", components: [], bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(link);
    expect(emu.setMmioPolicy).not.toHaveBeenCalled();
  });
  it("passes non-v3 links through untouched", () => {
    const link = { v: 2, board: "pico" } as SharedState;
    const { result, rerender, emu } = setup(link);
    emu.bootConfigReady = false;
    rerender();
    expect(result.current.incomingToApply).toBe(link);
    expect(emu.setMmioPolicy).not.toHaveBeenCalled();
  });
});

it("waits for the canonical component config before applying firmware", () => {
  const link: SharedState = { v: 3, board: "blue-pill", components: ["24c02,scl=PB6,sda=PB7"] };
  const { emu, result, rerender } = setup(link);
  expect(emu.setComponents).toHaveBeenCalledWith(link.components);
  expect(result.current.incomingToApply).toBeUndefined();
  const canonical = ["24c02@0x50,scl=PB6,sda=PB7"];
  emu.acceptedComponentSpecs = { requested: link.components!, canonical };
  emu.bootConfig = { ...emu.bootConfig, components: canonical };
  rerender();
  expect(result.current.incomingToApply).toBe(link);
});

it("opens a link whose components the bridge rejects, without them, and reports why", () => {
  const link: SharedState = { v: 3, board: "pico", components: ["24c02,scl=PB8,sda=PB9"] };
  const { emu, result, rerender } = setup(link);
  expect(emu.setComponents).toHaveBeenCalledWith(link.components);
  expect(result.current.incomingToApply).toBeUndefined();
  emu.busComponents = { ...emu.busComponents, supported: false, error: "pico does not support bus components", errorFor: link.components! };
  rerender();
  expect(result.current.incomingToApply).toBe(link);
  expect(result.current.componentsRejected).toBe("pico does not support bus components");
});

it("clears earlier wiring before a plain firmware link but leaves state links alone", () => {
  const config: BootConfig = { mmio: "strict", bootRom: null, components: ["24c02@0x50,scl=PB6,sda=PB7"] };
  const firmware = setup({ v: 1, board: "blue-pill", sample: "blink" }, config);
  expect(firmware.emu.setComponents).toHaveBeenCalledWith([]);
  expect(firmware.result.current.incomingToApply).toBeUndefined();
  const state = setup({ v: 2, board: "blue-pill", state: new Uint8Array() }, config);
  expect(state.emu.setComponents).not.toHaveBeenCalled();
  expect(state.result.current.incomingToApply?.v).toBe(2);
});

it("asks for a link's components even when the panel shows an earlier error", () => {
  const link: SharedState = { v: 3, board: "blue-pill", components: ["24c02@0x50,scl=PB6,sda=PB7"] };
  const config: BootConfig = { mmio: "strict", bootRom: null, components: [] };
  const emu = { wasmReady: true, bootConfigReady: true, bootConfig: config, acceptedComponentSpecs: null as { requested: string[]; canonical: string[] } | null, busComponents: { supported: true, componentStatus: [], error: "unknown pin PZ9" as string | null, errorFor: ["24c02,scl=PZ9,sda=PB7"] as string[] | null }, setComponents: vi.fn(), setMmioPolicy: vi.fn(), setBootRom: vi.fn(), clearBootRom: vi.fn() };
  const session = { speed: 1, setSpeed: vi.fn(), components: [], mmio: "strict" as const, rom: null, apply: vi.fn() };
  const { result, rerender } = renderHook(() => useSharedBootGate(link, emu, session));
  expect(emu.setComponents).toHaveBeenCalledWith(link.components);
  rerender();
  expect(result.current.componentsRejected).toBeNull();
  expect(result.current.incomingToApply).toBeUndefined();
  emu.bootConfig = { ...config, components: link.components! };
  rerender();
  expect(result.current.incomingToApply).toBe(link);
});

it("clears the tab's earlier components before opening a link whose components are rejected", () => {
  const link: SharedState = { v: 3, board: "blue-pill", components: ["24c02,scl=PZ6,sda=PB7"] };
  const config: BootConfig = { mmio: "strict", bootRom: null, components: ["24c02@0x50,scl=PB6,sda=PB7"] };
  const { emu, result, rerender } = setup(link, config);
  expect(emu.setComponents).toHaveBeenLastCalledWith(link.components);
  emu.busComponents = { ...emu.busComponents, error: "unknown pin PZ6", errorFor: link.components! };
  rerender();
  expect(result.current.componentsRejected).toBe("unknown pin PZ6");
  expect(emu.setComponents).toHaveBeenLastCalledWith([]);
  expect(result.current.incomingToApply).toBeUndefined();
  rerender();
  expect(emu.setComponents).toHaveBeenCalledTimes(2);
  emu.bootConfig = { ...config, components: [] };
  rerender();
  expect(result.current.incomingToApply).toBe(link);
  expect(result.current.componentsRejected).toBe("unknown pin PZ6");
});
