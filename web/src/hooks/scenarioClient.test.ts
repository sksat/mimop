import { describe, expect, it } from "vitest";
import { initialScenarioClientState as initial, scenarioClientReducer as reduce, scenarioIsBusy, scenarioMessageAccepted } from "./scenarioClient";

describe("scenario client", () => {
  it("runs, filters stale epochs, and accepts completion", () => {
    const loading = reduce(initial, { type: "run" });
    expect(scenarioIsBusy(loading.status)).toBe(true);
    expect(reduce(loading, { type: "message", event: { type: "scenario_started", epoch: 1 }, epoch: 2, compileRequestId: 0 })).toBe(loading);
    const running = reduce(loading, { type: "message", event: { type: "scenario_started", epoch: 2 }, epoch: 2, compileRequestId: 0 });
    expect(running.status).toBe("running");
    expect(scenarioMessageAccepted({ type: "scenario_progress", epoch: 1, tick: 3 }, 2)).toBe(false);
    expect(scenarioMessageAccepted({ type: "scenario_progress", epoch: 2, tick: 3 }, 2)).toBe(true);
    const done = { type: "scenario_done" as const, epoch: 2, passed: true, tick: 7, outcome: {}, text: "ok", log: [] };
    expect(reduce(running, { type: "message", event: done, epoch: 2, compileRequestId: 0 })).toMatchObject({ status: "done", result: done });
  });
  it("keeps compile request ordering and recovery message", () => {
    const old = { type: "scenario_compiled" as const, epoch: 0, requestId: 3, diagnostics: ["old"] };
    expect(reduce(initial, { type: "message", event: old, epoch: 0, compileRequestId: 4 })).toBe(initial);
    expect(reduce(initial, { type: "force_stop" })).toMatchObject({ status: "error", error: "Scenario did not stop; emulator state was reset." });
    expect(reduce(reduce(initial, { type: "run" }), { type: "stop_loading" }).status).toBe("stopped");
  });
  it("keeps the worker's fatal error through a recovery load", () => {
    const running = reduce(reduce(initial, { type: "run" }), { type: "message", event: { type: "scenario_started", epoch: 2 }, epoch: 2, compileRequestId: 0 });
    const failed = reduce(running, { type: "message", event: { type: "scenario_fatal", message: "Error: recursive use of an object" }, epoch: 2, compileRequestId: 0 });
    expect(failed).toMatchObject({ status: "error", error: "Scenario aborted: Error: recursive use of an object; emulator state was reset." });
    expect(reduce(failed, { type: "load" }).status).toBe("idle");
  });
  it("clears compile-error status when a later compile has no diagnostics", () => {
    const failed = reduce(initial, { type: "message", event: { type: "scenario_compile_error", epoch: 0, diagnostics: ["bad"] }, epoch: 0, compileRequestId: 2 });
    const fixed = reduce(failed, { type: "message", event: { type: "scenario_compiled", epoch: 0, requestId: 2, diagnostics: [] }, epoch: 0, compileRequestId: 2 });
    expect(fixed).toMatchObject({ status: "idle", diagnostics: [] });
  });
});
