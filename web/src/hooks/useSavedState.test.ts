import { describe, expect, it, vi } from "vitest";
import { stateEnvelope } from "../share/stateEnvelopeFixture";
import { validateStateFile, stateFileName } from "./useSavedState";

describe("saved state files", () => {
  it("names downloads using board and tick", () => expect(stateFileName("pico", 123)).toBe("pico-tick123.state"));
  it("rejects another board with both board names", () => {
    expect(() => validateStateFile(stateEnvelope("rp-pico"), "pico2")).toThrow(/Raspberry Pi Pico.*Raspberry Pi Pico 2|Raspberry Pi Pico 2.*Raspberry Pi Pico/);
  });
  it("rejects files above the Rust web bridge cap", () => {
    const bytes = new Uint8Array(8 * 1024 * 1024 + 1);
    expect(() => validateStateFile(bytes, "pico")).toThrow(/8 MiB/);
    vi.restoreAllMocks();
  });
});
