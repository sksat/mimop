import { describe, expect, it } from "vitest";
import { deriveEmulatorUiState } from "./emulatorUiState";

describe("deriveEmulatorUiState", () => {
  it.each([
    [{ loaded: false }, "no-firmware"],
    [{ loaded: false, loading: true }, "loading"],
    [{ loaded: false, loadError: "bad ELF" }, "load-failed"],
    [{ loaded: true }, "ready"],
    [{ loaded: true, running: true }, "running"],
    [{ loaded: true, hasStarted: true }, "paused"],
    [{ loaded: true, halted: true }, "halted"],
  ] as const)("derives %j as %s", (input, expected) => {
    expect(deriveEmulatorUiState(input)).toBe(expected);
  });

  it("failed reload replaces a previous success and success restores ready", () => {
    expect(deriveEmulatorUiState({ loaded: true, hasStarted: true })).toBe("paused");
    expect(deriveEmulatorUiState({ loaded: false, loading: true })).toBe("loading");
    expect(deriveEmulatorUiState({ loaded: false, loadError: "invalid" })).toBe("load-failed");
    expect(deriveEmulatorUiState({ loaded: true })).toBe("ready");
  });
});
