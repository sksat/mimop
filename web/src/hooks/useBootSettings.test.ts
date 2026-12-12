import { act, renderHook } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useBootSettings } from "./useBootSettings";

const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
describe("useBootSettings", () => {
  it("keeps only validated ROM bytes in memory and applies pending MMIO", () => {
    const { result } = renderHook(useBootSettings);
    const bytes = new Uint8Array([1, 2, 3]);
    act(() => result.current.apply({ mmio: "lenient", bootRom: info }, bytes));
    expect(result.current.mmio).toBe("lenient");
    expect(result.current.rom).toEqual({ bytes, info });
    act(() => result.current.apply({ mmio: "strict", bootRom: null }, null));
    expect(result.current.rom).toBeNull();
  });

  it("forgets the ROM when a restored state boots direct", () => {
    const { result } = renderHook(useBootSettings);
    act(() => result.current.apply({ mmio: "strict", bootRom: info }, new Uint8Array([1])));
    act(() => result.current.apply({ mmio: "strict", bootRom: null }));
    expect(result.current.rom).toBeNull();
  });

  it("keeps the ROM bytes when a restored state booted from the same ROM", () => {
    const { result } = renderHook(useBootSettings);
    const bytes = new Uint8Array([1]);
    act(() => result.current.apply({ mmio: "strict", bootRom: info }, bytes));
    act(() => result.current.apply({ mmio: "lenient", bootRom: info }));
    expect(result.current.rom).toEqual({ bytes, info });
  });
});
