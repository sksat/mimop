import type { EmulatorUiState } from "../hooks/emulatorUiState";

interface StatusBarProps {
  board: string;
  state: EmulatorUiState;
  haltReason: string | undefined;
}

export function StatusBar({ board, state, haltReason }: StatusBarProps) {
  const label: Record<EmulatorUiState, string> = {
    "no-firmware": "No firmware",
    loading: "Loading…",
    "load-failed": "Load failed",
    ready: "Ready",
    running: "Running",
    paused: "Paused",
    halted: `Halted${haltReason ? `: ${haltReason}` : ""}`,
  };
  return (
    <div className="status-bar">
      <span>Board: {board}</span>
      <span role="status" aria-live="polite" className={`status-${state}`}>
        {label[state]}
      </span>
    </div>
  );
}
