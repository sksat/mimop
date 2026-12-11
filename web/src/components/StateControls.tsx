import { useRef } from "react";
import type { Board } from "../wasm";
import { useSavedState } from "../hooks/useSavedState";

interface Props {
  board: Board;
  loaded: boolean;
  wasmReady?: boolean;
  running: boolean;
  scenarioRunning: boolean;
  loadInProgress?: boolean;
  saveState: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>;
  restoreState: (data: Uint8Array) => Promise<unknown>;
}

export function StateControls({ board, loaded, wasmReady = true, running, scenarioRunning, loadInProgress = false, saveState, restoreState }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const state = useSavedState(board, saveState, restoreState);
  const commonReason = !wasmReady ? "Wait for the emulator to load" : loadInProgress ? "Wait for the firmware to load" : running ? "Pause the emulator first" : scenarioRunning ? "Stop the scenario first" : undefined;
  const saveReason = commonReason ?? (!loaded ? "Load firmware or a state first" : undefined);
  return <div className="state-controls" role="group" aria-label="Saved state controls">
    <button type="button" className="btn" disabled={!!saveReason} title={saveReason} onClick={() => void state.save()}>Save state</button>
    <button type="button" className="btn" disabled={!!commonReason} title={commonReason} onClick={() => input.current?.click()}>Load state</button>
    <input ref={input} type="file" accept=".state" aria-label="State file" style={{ display: "none" }} onChange={(event) => { const file = event.target.files?.[0]; if (file) void state.load(file); event.target.value = ""; }} />
    {state.error && <div role="alert" className="notice notice-error">{state.error}<button type="button" aria-label="Dismiss state error" onClick={state.dismissError}>Dismiss</button></div>}
  </div>;
}
