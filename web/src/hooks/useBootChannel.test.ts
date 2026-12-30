import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { useBootChannel } from "./useBootChannel";
import type { BootSession } from "./useBootSettings";

const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const direct = { mode: "direct" as const, mmio: "strict" as const };

describe("useBootChannel", () => {
  it("replays session settings, counts acknowledgments, then accepts changes", () => {
    const bytes = new Uint8Array([1, 2]);
    const apply = vi.fn();
    const send = vi.fn();
    const session = { current: { speed: 1, setSpeed: vi.fn(), components: [], mmio: "lenient", rom: { bytes, info }, apply } as BootSession };
    const { result } = renderHook(() => useBootChannel(send, session));
    act(() => result.current.init("pico"));
    expect(send).toHaveBeenCalledWith({ type: "set_mmio_policy", policy: "lenient" });
    expect(send).toHaveBeenCalledWith({ type: "set_boot_rom", data: bytes });
    act(() => { expect(result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: null }, live: direct }, false)).toBe(false); });
    expect(result.current.bootConfigReady).toBe(false);
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "lenient", components: [], bootRom: null }, live: direct }, false); });
    expect(result.current.bootConfigReady).toBe(false);
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "lenient", components: [], bootRom: info }, live: direct }, false); });
    expect(result.current.bootConfigReady).toBe(true);
    act(() => { expect(result.current.setMmioPolicy("strict", true)).toBe(true); });
    expect(result.current.bootSettingBusy).toBe(true);
    act(() => { expect(result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: info }, live: direct }, true)).toBe(true); });
    expect(result.current.bootSettingBusy).toBe(false);
    expect(apply).toHaveBeenCalledWith({ mmio: "strict", components: [], bootRom: info }, undefined);
  });
  it("rejects duplicate changes and clears a failed command", () => {
    const send = vi.fn();
    const { result } = renderHook(() => useBootChannel(send, { current: undefined }));
    act(() => result.current.init("pico"));
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: null }, live: direct }, false); });
    act(() => { expect(result.current.setBootRom(new Uint8Array([1]), true)).toBe(true); });
    act(() => { expect(result.current.clearBootRom(true)).toBe(false); });
    act(() => result.current.acceptError());
    expect(result.current.bootSettingBusy).toBe(false);
    act(() => { expect(result.current.clearBootRom(true)).toBe(true); });
  });
  it("holds a change until the worker accepted its initial settings", () => {
    const event = (mmio: "strict" | "lenient", bootRom: typeof info | null = null) => ({ type: "boot_config" as const, config: { mmio, components: [], bootRom }, live: direct });
    for (const failReplay of [false, true]) {
      const send = vi.fn();
      const bytes = new Uint8Array([1]);
      const session = { current: { speed: 1, setSpeed: vi.fn(), components: [], mmio: "lenient", rom: null, apply: vi.fn() } as BootSession };
      const { result, unmount } = renderHook(() => useBootChannel(send, session));
      act(() => { expect(result.current.setBootRom(bytes, true)).toBe(true); });
      expect(result.current.bootSettingBusy).toBe(true);
      act(() => result.current.init("pico"));
      act(() => { result.current.acceptConfig(event("strict"), false); });
      expect(send).not.toHaveBeenCalledWith({ type: "set_boot_rom", data: bytes });
      act(() => { if (failReplay) result.current.acceptError("no"); else result.current.acceptConfig(event("lenient"), false); });
      expect(send).toHaveBeenLastCalledWith({ type: "set_boot_rom", data: bytes });
      expect(result.current.bootSettingBusy).toBe(true);
      act(() => { result.current.acceptConfig(event("strict", info), false); });
      expect(result.current.bootSettingBusy).toBe(false);
      expect(session.current.apply).toHaveBeenLastCalledWith(expect.anything(), bytes);
      unmount();
    }
  });
  it("does not take a replay acknowledgment for a held change after another replay failed", () => {
    const send = vi.fn();
    const bytes = new Uint8Array([1]);
    const apply = vi.fn();
    const session = { current: { speed: 1, setSpeed: vi.fn(), components: ["bad"], mmio: "lenient", rom: null, apply } as BootSession };
    const config = (mmio: "strict" | "lenient", bootRom: typeof info | null = null) => ({ type: "boot_config" as const, config: { mmio, components: [], bootRom }, live: direct });
    const { result } = renderHook(() => useBootChannel(send, session));
    act(() => { result.current.setBootRom(bytes, true); });
    act(() => result.current.init("pico"));
    act(() => { result.current.acceptConfig(config("strict"), false); });
    act(() => result.current.acceptError("bad component"));
    expect(result.current.bootConfigReady).toBe(false);
    expect(send).not.toHaveBeenCalledWith({ type: "set_boot_rom", data: bytes });
    act(() => { result.current.acceptConfig(config("lenient"), false); });
    expect(send).toHaveBeenLastCalledWith({ type: "set_boot_rom", data: bytes });
    expect(result.current.bootSettingBusy).toBe(true);
    expect(apply).not.toHaveBeenCalled();
    act(() => { result.current.acceptConfig(config("lenient", info), false); });
    expect(result.current.bootSettingBusy).toBe(false);
    expect(apply).toHaveBeenCalledWith(expect.objectContaining({ bootRom: info }), bytes);
  });
  it("does not ask for a reload after a ROM picked for a restore", () => {
    const send = vi.fn();
    const { result } = renderHook(() => useBootChannel(send, { current: undefined }));
    act(() => result.current.init("pico"));
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: null }, live: direct }, false); });
    act(() => { expect(result.current.setBootRomForRestore(new Uint8Array([1]), true)).toBe(true); });
    act(() => { expect(result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: info }, live: direct }, true)).toBe(false); });
    act(() => { expect(result.current.setMmioPolicy("lenient", true)).toBe(true); });
    act(() => { expect(result.current.acceptConfig({ type: "boot_config", config: { mmio: "lenient", components: [], bootRom: info }, live: direct }, true)).toBe(true); });
  });
  it("keeps the accepted component request through the reload that follows it", () => {
    const send = vi.fn();
    const { result } = renderHook(() => useBootChannel(send, { current: undefined }));
    act(() => result.current.init("nucleo-f411re"));
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: null }, live: direct }, false); });
    const requested = ["24c02,scl=pb8,sda=pb9"];
    const canonical = ["24c02@0x50,scl=PB8,sda=PB9"];
    act(() => { expect(result.current.change({ type: "set_components", specs: requested }, undefined, true)).toBe(true); });
    act(() => { expect(result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: canonical, bootRom: null }, live: direct }, true)).toBe(true); });
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: canonical, bootRom: null }, live: direct }, true); });
    expect(result.current.acceptedComponentSpecs).toEqual({ requested, canonical });
  });
  it("tags a component rejection with the list it rejected and forgets it on a new board", () => {
    const send = vi.fn();
    const { result } = renderHook(() => useBootChannel(send, { current: undefined }));
    act(() => result.current.init("blue-pill"));
    act(() => { result.current.acceptConfig({ type: "boot_config", config: { mmio: "strict", components: [], bootRom: null }, live: direct }, false); });
    const specs = ["24c02,scl=PZ6,sda=PB7"];
    act(() => { expect(result.current.change({ type: "set_components", specs }, undefined, true)).toBe(true); });
    act(() => result.current.acceptError("unknown pin PZ6"));
    expect(result.current.busComponents).toMatchObject({ error: "unknown pin PZ6", errorFor: specs });
    act(() => result.current.init("nucleo-f411re"));
    expect(result.current.busComponents).toMatchObject({ error: null, errorFor: null });
  });
});
