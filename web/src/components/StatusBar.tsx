import type { EmulatorUiState } from "../hooks/emulatorUiState";

interface StatusBarProps {
  state: EmulatorUiState;
  haltReason: string | undefined;
}

export function StatusBar({ state, haltReason }: StatusBarProps) {
  const label: Record<EmulatorUiState, string> = {
    "no-firmware": "No firmware",
    loading: "Loading…",
    "load-failed": "Load failed",
    ready: "Ready",
    running: "Running",
    "scenario-running": "Scenario running",
    "scenario-loading": "Loading scenario",
    paused: "Paused",
    halted: `Halted${haltReason ? `: ${haltReason}` : ""}`,
  };
  return (
    <span role="status" aria-live="polite" aria-label="Emulator state" className={`emulator-state status-${state}`}>
      <span className="state-led" aria-hidden="true" />
      <span>
        {label[state]}
      </span>
    </span>
  );
}
