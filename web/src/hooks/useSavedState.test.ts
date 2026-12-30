import { act, renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { stateEnvelope } from "../share/stateEnvelopeFixture";
import { RequiredBootRomError } from "../boot/requiredRom";
import { validateStateFile, stateFileName, useSavedState } from "./useSavedState";

describe("saved state files", () => {
  it("names downloads using board and tick", () => expect(stateFileName("pico", 123)).toBe("pico-tick123.state"));
  it("identifies the saved board and rejects unknown boards", () => {
    expect(validateStateFile(stateEnvelope("rp-pico"))).toBe("pico");
    expect(validateStateFile(stateEnvelope("rp-pico2"))).toBe("pico2");
    expect(() => validateStateFile(stateEnvelope("unknown"))).toThrow(/unknown/);
  });
  it("rejects files above the Rust web bridge cap", () => {
    const bytes = new Uint8Array(8 * 1024 * 1024 + 1);
    expect(() => validateStateFile(bytes)).toThrow(/8 MiB/);
    vi.restoreAllMocks();
  });
  it("reports a wrong ROM and retries only for the complete matching SHA", async () => {
    const sha = "a".repeat(64);
    const restore = vi.fn().mockRejectedValueOnce(new RequiredBootRomError("Select ROM", { sha256: sha, known: null })).mockResolvedValueOnce(undefined);
    const { result, rerender } = renderHook(({ romSha }) => useSavedState("pico", vi.fn(), restore, romSha), { initialProps: { romSha: undefined as string | undefined } });
    const file = stateEnvelope();
    await act(async () => { await result.current.load(file); });
    expect(result.current.needsRom).toBe(true);
    rerender({ romSha: "a".repeat(12) + "b".repeat(52) });
    expect(result.current.error).toMatch(/does not match/);
    expect(restore).toHaveBeenCalledTimes(1);
    rerender({ romSha: sha });
    await waitFor(() => expect(restore).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(result.current.needsRom).toBe(false));
  });
});
