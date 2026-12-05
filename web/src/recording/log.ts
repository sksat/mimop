import type { RecordedInput } from "./types";

/**
 * `driven` is the live host drive per pin, kept apart from `entries`: the log
 * stops growing when truncated and outlives a board reload when invalidated,
 * but the drawing must always show what the board currently has applied,
 * including drives retained by the scenario bridge after a run.
 */
export interface RecordingState {
  entries: RecordedInput[];
  status: "idle" | "recording" | "invalid";
  reason?: string;
  truncated: boolean;
  driven: Readonly<Record<number, "high" | "low">>;
}
export const RECORDING_MAX_ENTRIES = 10000;
/** Scenario completion replaces the drive view without making the log valid for export. */
export type RecordingEvent = { type: "fresh" } | { type: "invalid"; reason: string } | { type: "applied"; entry: RecordedInput } | { type: "host_drives"; driven: RecordingState["driven"] };
export function initialRecording(): RecordingState {
  return { entries: [], status: "idle", truncated: false, driven: {} };
}
function applyDrive(driven: RecordingState["driven"], entry: RecordedInput): RecordingState["driven"] {
  const { action } = entry;
  if (action.kind !== "gpio") return driven;
  const next = { ...driven };
  if (action.level === "release") delete next[action.pin];
  else next[action.pin] = action.level;
  return next;
}
export function recordingReducer(s: RecordingState, ev: RecordingEvent): RecordingState {
  switch (ev.type) {
    case "fresh":
      return { entries: [], status: "recording", truncated: false, driven: {} };
    case "invalid":
      return { ...s, status: "invalid", reason: ev.reason, driven: {} };
    case "host_drives":
      return { ...s, driven: ev.driven };
    case "applied": {
      const driven = applyDrive(s.driven, ev.entry);
      if (s.entries.length >= RECORDING_MAX_ENTRIES) return { ...s, truncated: true, driven };
      return { ...s, entries: [...s.entries, ev.entry], driven };
    }
  }
}
export function exportBlockReason(s: RecordingState): string | undefined {
  if (s.truncated) return `Recording exceeded ${RECORDING_MAX_ENTRIES} inputs`;
  if (s.status === "invalid") return s.reason ?? "Recording is invalid";
  if (s.status !== "recording") return "Load firmware to start recording";
  return undefined;
}
export function drivenPins(s: RecordingState): Map<number, "high" | "low"> {
  return new Map(Object.entries(s.driven).map(([pin, level]) => [Number(pin), level]));
}
