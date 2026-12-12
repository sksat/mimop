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
});
