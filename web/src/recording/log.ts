import type { RecordedInput } from "./types";

/**
 * `driven`, `analog` and `ethernet` are live host inputs, kept apart from `entries`: the log
 * stops growing when truncated and outlives a board reload when invalidated,
 * but the drawing must always show what the board currently has applied,
 * including inputs retained by the scenario bridge after a run.
 */
export interface RecordingState {
  entries: RecordedInput[];
  /** "joined": the inputs before this client came are not known here. */
  status: "idle" | "recording" | "invalid" | "joined";
  reason?: string;
  truncated: boolean;
  driven: Readonly<Record<number, "high" | "low">>;
  ethernet: boolean;
  analog: Readonly<Record<number, number>>;
}
export const RECORDING_MAX_ENTRIES = 10000;
/** Scenario completion replaces the drive view without making the log valid for export. */
export type RecordingEvent = { type: "fresh" } | { type: "invalid"; reason: string } | { type: "applied"; entry: RecordedInput } | { type: "host_drives"; driven: RecordingState["driven"]; ethernet?: boolean; analog?: RecordingState["analog"] };
export function initialRecording(): RecordingState {
  return { entries: [], status: "idle", truncated: false, driven: {}, analog: {}, ethernet: false };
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
      return { entries: [], status: "recording", truncated: false, driven: {}, analog: {}, ethernet: false };
    case "invalid":
      return { ...s, status: "invalid", reason: ev.reason, driven: {}, analog: {}, ethernet: false };
    case "host_drives":
      return { ...s, driven: ev.driven, ethernet: ev.ethernet ?? false, analog: ev.analog ?? {} };
    case "applied": {
      const ethernet = ev.entry.action.kind === "ethernet" ? ev.entry.action.plugged : s.ethernet;
      const driven = applyDrive(s.driven, ev.entry);
      const analog = ev.entry.action.kind === "adc" ? { ...s.analog, [ev.entry.action.channel]: ev.entry.action.millivolts } : s.analog;
      if (s.status === "idle") return { ...s, driven, analog, ethernet };
      if (s.entries.length >= RECORDING_MAX_ENTRIES) return { ...s, truncated: true, driven, analog, ethernet };
      return { ...s, entries: [...s.entries, ev.entry], driven, analog, ethernet };
    }
  }
}
export function exportBlockReason(s: RecordingState): string | undefined {
  if (s.truncated) return `Recording exceeded ${RECORDING_MAX_ENTRIES} inputs`;
  if (s.status === "joined") return "Joined an existing session";
  if (s.status === "invalid") return s.reason ?? "Recording is invalid";
  if (s.status !== "recording") return "Load firmware to start recording";
  return undefined;
}
export function drivenPins(s: RecordingState): Map<number, "high" | "low"> {
  return new Map(Object.entries(s.driven).map(([pin, level]) => [Number(pin), level]));
}

export function analogLevels(s: Pick<RecordingState, "analog">): Map<number, number> {
  return new Map(Object.entries(s.analog).map(([channel, millivolts]) => [Number(channel), millivolts]));
}
