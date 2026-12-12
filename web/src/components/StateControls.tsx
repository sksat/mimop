import { useRef, useState } from "react";
import type { useSavedState } from "../hooks/useSavedState";
import { RomFilePicker } from "./RomFilePicker";

interface Props {
  loaded: boolean;
  wasmReady?: boolean;
  running: boolean;
  scenarioRunning: boolean;
  loadInProgress?: boolean;
  state: ReturnType<typeof useSavedState>;
}

export function StateControls({ loaded, wasmReady = true, running, scenarioRunning, loadInProgress = false, state }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [romFileError, setRomFileError] = useState<string | null>(null);
  const commonReason = !wasmReady ? "Wait for the emulator to load" : loadInProgress ? "Wait for the firmware to load" : running ? "Pause the emulator first" : scenarioRunning ? "Stop the scenario first" : undefined;
  const saveReason = commonReason ?? (!loaded ? "Load firmware or a state first" : undefined);
  return (
    <div className="state-controls" role="group" aria-label="Saved state controls">
      <button
        type="button"
        className="btn"
        aria-disabled={!!saveReason}
        aria-describedby={saveReason ? "save-state-hint" : undefined}
        title={saveReason}
        onClick={() => { if (!saveReason) void state.save(); }}
      >
        Save state
      </button>
      <button
        type="button"
        className="btn"
        aria-disabled={!!commonReason}
        aria-describedby={commonReason ? "load-state-hint" : undefined}
        title={commonReason}
        onClick={() => { if (!commonReason) input.current?.click(); }}
      >
        Load state
      </button>
      {saveReason && <span id="save-state-hint" className="visually-hidden">{saveReason}</span>}
      {commonReason && <span id="load-state-hint" className="visually-hidden">{commonReason}</span>}
      <input
        ref={input}
        type="file"
        accept=".state"
        aria-label="State file"
        style={{ display: "none" }}
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file) void state.load(file);
          event.target.value = "";
        }}
      />
      {state.error && (
        <div role="alert" className="notice notice-error">
          {state.error}
          {state.needsRom && state.selectRom && <RomFilePicker label="Select required boot ROM" inputLabel="Required boot ROM file" expectedSize={state.expectedRomSize} onError={setRomFileError} onRom={(bytes) => { setRomFileError(null); state.selectRom?.(bytes); }} />}
          {romFileError && <span>{romFileError}</span>}
          <button type="button" aria-label="Dismiss state error" onClick={state.dismissError}>Dismiss</button>
        </div>
      )}
    </div>
  );
}
