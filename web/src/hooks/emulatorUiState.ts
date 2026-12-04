/** Priority: loading, load failure, scenario running, no firmware, halted, running, then idle. */
export type EmulatorUiState =
  | "no-firmware"
  | "loading"
  | "load-failed"
  | "ready"
  | "running"
  | "scenario-running"
  | "paused"
  | "halted";

interface StateInput {
  loaded: boolean;
  loading?: boolean;
  loadError?: string | null;
  running?: boolean;
  scenarioRunning?: boolean;
  halted?: boolean;
  tick?: number;
}

/** At tick zero the loaded firmware has not advanced. */
export function deriveEmulatorUiState(input: StateInput): EmulatorUiState {
  if (input.loading) return "loading";
  if (input.loadError) return "load-failed";
  if (input.scenarioRunning) return "scenario-running";
  if (!input.loaded) return "no-firmware";
  if (input.halted) return "halted";
  if (input.running) return "running";
  return (input.tick ?? 0) > 0 ? "paused" : "ready";
}
