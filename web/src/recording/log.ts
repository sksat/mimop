import type { RecordedInput } from "./types";

export interface RecordingState { entries: RecordedInput[]; status: "idle" | "recording" | "invalid"; reason?: string; truncated: boolean }
export const RECORDING_MAX_ENTRIES = 10000;
export type RecordingEvent = { type: "fresh" } | { type: "invalid"; reason: string } | { type: "applied"; entry: RecordedInput };
export function initialRecording(): RecordingState { return { entries: [], status: "idle", truncated: false }; }
export function recordingReducer(s: RecordingState, ev: RecordingEvent): RecordingState {
  switch (ev.type) {
    case "fresh": return { entries: [], status: "recording", truncated: false };
    case "invalid": return { ...s, status: "invalid", reason: ev.reason };
    case "applied": return s.entries.length >= RECORDING_MAX_ENTRIES
      ? (s.truncated ? s : { ...s, truncated: true })
      : { ...s, entries: [...s.entries, ev.entry] };
  }
}
export function exportBlockReason(s: RecordingState): string | undefined {
  if (s.truncated) return `Recording exceeded ${RECORDING_MAX_ENTRIES} inputs`;
  if (s.status === "invalid") return s.reason ?? "Recording is invalid";
  if (s.status !== "recording") return "Load firmware to start recording";
  return undefined;
}
export function drivenPins(s: RecordingState): Map<number, "high" | "low"> {
  const pins = new Map<number, "high" | "low">();
  for (const { action } of s.entries) if (action.kind === "gpio") {
    if (action.level === "release") pins.delete(action.pin);
    else pins.set(action.pin, action.level);
  }
  return pins;
}
