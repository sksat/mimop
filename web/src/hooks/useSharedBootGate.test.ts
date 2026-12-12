import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { SharedState } from "../share/link";
import type { BootConfig } from "../boot/bootConfig";
import { useSharedBootGate } from "./useSharedBootGate";

const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const romLink = { v: 3, board: "pico", boot: "rom", rom: info.sha256 } as SharedState;
function setup(link: SharedState, config: BootConfig = { mmio: "strict", bootRom: null }, rom: { bytes: Uint8Array; info: typeof info } | null = null) {
  const emu = { wasmReady: true, bootConfigReady: true, bootConfig: config, setMmioPolicy: vi.fn(), setBootRom: vi.fn(), clearBootRom: vi.fn() };
  const session = { mmio: "strict" as const, rom, apply: vi.fn() };
  const hook = renderHook(() => useSharedBootGate(link, emu, session));
  return { ...hook, emu, session };
}

describe("useSharedBootGate", () => {
  it("applies MMIO before opening the v3 gate", () => {
    const link = { v: 3, board: "pico", mmio: "lenient" } as SharedState;
    const { result, rerender, emu } = setup(link);
    expect(result.current.incomingToApply).toBeUndefined();
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("lenient");
    emu.bootConfig = { mmio: "lenient", bootRom: null };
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
    emu.bootConfig = { mmio: "strict", bootRom: info };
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
    const { result, rerender, emu } = setup(romLink, { mmio: "strict", bootRom: { ...info, sha256: "b".repeat(64) } });
    act(() => result.current.bootDirect());
    expect(emu.clearBootRom).toHaveBeenCalledOnce();
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(romLink);
  });
  it("resets a lenient ROM session to the defaults a v1 link implies", () => {
    const link = { v: 1, board: "pico" } as SharedState;
    const { result, rerender, emu } = setup(link, { mmio: "lenient", bootRom: info });
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("strict");
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", bootRom: info };
    rerender();
    expect(emu.clearBootRom).toHaveBeenCalledOnce();
    expect(result.current.incomingToApply).toBeUndefined();
    emu.bootConfig = { mmio: "strict", bootRom: null };
    rerender();
    expect(result.current.incomingToApply).toBe(link);
  });
  it("treats a field a v3 link leaves out as its default", () => {
    const { result, rerender, emu } = setup(romLink, { mmio: "lenient", bootRom: info });
    expect(emu.setMmioPolicy).toHaveBeenCalledWith("strict");
    emu.bootConfig = { mmio: "strict", bootRom: info };
    rerender();
    expect(result.current.incomingToApply).toBe(romLink);
  });
  it("stays open when the user changes settings after it opened", () => {
    const link = { v: 1, board: "pico" } as SharedState;
    const { result, rerender, emu } = setup(link);
    expect(result.current.incomingToApply).toBe(link);
    emu.bootConfig = { mmio: "lenient", bootRom: null };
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
