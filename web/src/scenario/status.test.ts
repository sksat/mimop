import { describe, expect, it } from "vitest";
import { diagnosticsOf, scenarioStatusLabel } from "./status";

describe("scenario status", () => {
  it("keeps each status label and time formatting", () => {
    expect(scenarioStatusLabel("running", 125000, 125000000, undefined, undefined)).toBe("Running");
    expect(scenarioStatusLabel("running", 250000, 125000000, undefined, undefined)).toBe("Running");
    expect(scenarioStatusLabel("done", 0, 1, true, undefined)).toBe("Passed");
    expect(scenarioStatusLabel("done", 0, 1, false, "assertion")).toBe("Failed: assertion at 0.00 ms");
    expect(scenarioStatusLabel("done", 0, 1, false, undefined)).toBe("Failed: unknown at 0.00 ms");
    expect(["compile-error", "loading-module", "stopped", "error", "idle"].map((status) => scenarioStatusLabel(status, 0, 1, undefined, undefined))).toEqual(["Compile error", "Loading scenario module", "Stopped", "Error", "Idle"]);
  });
  it("keeps only positioned diagnostics and defaults the message", () => {
    expect(diagnosticsOf([null, { line: 2, column: 3 }, { line: 4, column: 5, message: "bad" }, { line: "6", column: 1 }])).toEqual([
      { line: 2, column: 3, message: "Compile error" },
      { line: 4, column: 5, message: "bad" },
    ]);
  });
});
