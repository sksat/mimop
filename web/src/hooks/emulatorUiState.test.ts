import { describe, expect, it } from "vitest";
import { deriveEmulatorUiState } from "./emulatorUiState";

describe("scenario UI priority", () => {
  it("places an active scenario below load failures and above ordinary runtime states", () => {
    expect(deriveEmulatorUiState({ loaded: true, scenarioRunning: true, running: true, halted: true })).toBe("scenario-running");
    expect(deriveEmulatorUiState({ loaded: true, loading: true, scenarioRunning: true })).toBe("loading");
    expect(deriveEmulatorUiState({ loaded: true, loadError: "bad", scenarioRunning: true })).toBe("load-failed");
    expect(deriveEmulatorUiState({ loaded: true, scenarioLoading: true })).toBe("scenario-loading");
  });
});

describe("deriveEmulatorUiState", () => {
  it.each([
    [{ loaded: false }, "no-firmware"],
    [{ loaded: false, loading: true }, "loading"],
    [{ loaded: false, loadError: "bad ELF" }, "load-failed"],
    [{ loaded: true }, "ready"],
    [{ loaded: true, running: true }, "running"],
    [{ loaded: true, tick: 1 }, "paused"],
    [{ loaded: true, halted: true }, "halted"],
  ] as const)("derives %j as %s", (input, expected) => {
    expect(deriveEmulatorUiState(input)).toBe(expected);
  });

  it("failed reload replaces a previous success and success restores ready", () => {
    expect(deriveEmulatorUiState({ loaded: true, tick: 1 })).toBe("paused");
    expect(deriveEmulatorUiState({ loaded: false, loading: true })).toBe("loading");
    expect(deriveEmulatorUiState({ loaded: false, loadError: "invalid" })).toBe("load-failed");
    expect(deriveEmulatorUiState({ loaded: true })).toBe("ready");
  });
});
