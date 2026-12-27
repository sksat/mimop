import { describe, expect, it } from "vitest";
import { analogLevels, drivenPins, exportBlockReason, initialRecording, recordingReducer, RECORDING_MAX_ENTRIES } from "./log";

describe("recording reducer", () => {
  it("shows host drives retained after a scenario without validating its old log", () => {
    const invalid = recordingReducer(initialRecording(), { type: "invalid", reason: "scenario ran" });
    const state = recordingReducer(invalid, { type: "host_drives", driven: { 2: "high", 3: "low" } });
    expect([...drivenPins(state)]).toEqual([[2, "high"], [3, "low"]]);
    expect(exportBlockReason(state)).toBe("scenario ran");
  });
  it("tracks ADC inputs through reset and replaces them after scenario", () => {
    let state = recordingReducer(initialRecording(), { type: "fresh" });
    state = recordingReducer(state, { type: "applied", entry: { tick: 1, action: { kind: "adc", channel: 0, millivolts: 1650 } } });
    state = recordingReducer(state, { type: "applied", entry: { tick: 2, action: { kind: "reset" } } });
    expect(analogLevels(state).get(0)).toBe(1650);
    state = recordingReducer(state, { type: "invalid", reason: "scenario ran" });
    expect(analogLevels(state).size).toBe(0);
    state = recordingReducer(state, { type: "host_drives", driven: {}, analog: { 2: 3300 } });
    expect([...analogLevels(state)]).toEqual([[2, 3300]]);
  });
  it("starts fresh, keeps applied inputs after invalidation, and tracks physical drives", () => {
    let state = recordingReducer(initialRecording(), { type: "fresh" });
    state = recordingReducer(state, { type: "applied", entry: { tick: 2, action: { kind: "gpio", pin: 3, level: "high" } } });
    state = recordingReducer(state, { type: "applied", entry: { tick: 3, action: { kind: "reset" } } });
    expect(drivenPins(state).get(3)).toBe("high");
    state = recordingReducer(state, { type: "applied", entry: { tick: 4, action: { kind: "gpio", pin: 5, level: "low" } } });
    state = recordingReducer(state, { type: "applied", entry: { tick: 5, action: { kind: "gpio", pin: 5, level: "release" } } });
    expect([...drivenPins(state)]).toEqual([[3, "high"]]);
    // The invalidating reload clears host drives even though the log is kept for display.
    state = recordingReducer(state, { type: "invalid", reason: "scenario ran" });
    expect(drivenPins(state).size).toBe(0);
    state = recordingReducer(state, { type: "applied", entry: { tick: 6, action: { kind: "gpio", pin: 4, level: "high" } } });
    expect([...drivenPins(state)]).toEqual([[4, "high"]]);
    expect(state.entries).toHaveLength(5);
    expect(exportBlockReason(state)).toBe("scenario ran");
    expect(recordingReducer(state, { type: "fresh" })).toEqual({ entries: [], status: "recording", truncated: false, driven: {}, analog: {}, ethernet: false });
  });

  it("caps entries and blocks truncated export", () => {
    let state = recordingReducer(initialRecording(), { type: "fresh" });
    for (let i = 0; i <= RECORDING_MAX_ENTRIES; i++) state = recordingReducer(state, { type: "applied", entry: { tick: i, action: { kind: "reset" } } });
    expect(state.entries).toHaveLength(RECORDING_MAX_ENTRIES);
    expect(state.truncated).toBe(true);
    expect(exportBlockReason(state)).toBeDefined();
    state = recordingReducer(state, { type: "applied", entry: { tick: RECORDING_MAX_ENTRIES + 1, action: { kind: "gpio", pin: 2, level: "low" } } });
    expect(state.entries).toHaveLength(RECORDING_MAX_ENTRIES);
    expect(drivenPins(state).get(2)).toBe("low");
  });
});

it("tracks the applied cable even after truncation and clears it on reload", () => {
  const entry = { tick: 0, action: { kind: "ethernet", plugged: true } } as const;
  const state = recordingReducer({ ...initialRecording(), entries: Array(RECORDING_MAX_ENTRIES).fill(entry) }, { type: "applied", entry });
  expect(state.ethernet).toBe(true);
  expect(recordingReducer(state, { type: "fresh" }).ethernet).toBe(false);
  expect(recordingReducer(initialRecording(), { type: "host_drives", driven: {}, ethernet: true }).ethernet).toBe(true);
});
