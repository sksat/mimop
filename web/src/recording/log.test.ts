import { describe, expect, it } from "vitest";
import { drivenPins, exportBlockReason, initialRecording, recordingReducer, RECORDING_MAX_ENTRIES } from "./log";

describe("recording reducer", () => {
  it("starts fresh, keeps applied inputs after invalidation, and tracks physical drives", () => {
    let state = recordingReducer(initialRecording(), { type: "fresh" });
    state = recordingReducer(state, { type: "applied", entry: { tick: 2, action: { kind: "gpio", pin: 3, level: "high" } } });
    state = recordingReducer(state, { type: "applied", entry: { tick: 3, action: { kind: "reset" } } });
    expect(drivenPins(state).get(3)).toBe("high");
    state = recordingReducer(state, { type: "invalid", reason: "scenario ran" });
    state = recordingReducer(state, { type: "applied", entry: { tick: 4, action: { kind: "gpio", pin: 3, level: "release" } } });
    expect(drivenPins(state).size).toBe(0);
    expect(state.entries).toHaveLength(3);
    expect(exportBlockReason(state)).toBe("scenario ran");
    expect(recordingReducer(state, { type: "fresh" })).toEqual({ entries: [], status: "recording", truncated: false });
  });

  it("caps entries and blocks truncated export", () => {
    let state = recordingReducer(initialRecording(), { type: "fresh" });
    for (let i = 0; i <= RECORDING_MAX_ENTRIES; i++) state = recordingReducer(state, { type: "applied", entry: { tick: i, action: { kind: "reset" } } });
    expect(state.entries).toHaveLength(RECORDING_MAX_ENTRIES);
    expect(state.truncated).toBe(true);
    expect(exportBlockReason(state)).toBeDefined();
  });
});
