/** Priority: loading, load failure, no firmware, halted, running, then idle. */
export type EmulatorUiState =
  | "no-firmware"
  | "loading"
  | "load-failed"
  | "ready"
  | "running"
  | "paused"
  | "halted";

interface StateInput {
  loaded: boolean;
  loading?: boolean;
  loadError?: string | null;
  running?: boolean;
  halted?: boolean;
  hasStarted?: boolean;
}

/** Idle is ready before the first run or step; afterward it is paused. */
export function deriveEmulatorUiState(input: StateInput): EmulatorUiState {
  if (input.loading) return "loading";
  if (input.loadError) return "load-failed";
  if (!input.loaded) return "no-firmware";
  if (input.halted) return "halted";
  if (input.running) return "running";
  return input.hasStarted ? "paused" : "ready";
}
