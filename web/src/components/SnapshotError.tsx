import { useState } from "react";
import type { useSavedState } from "../hooks/useSavedState";
import { RomFilePicker } from "./RomFilePicker";

interface Props {
  state: ReturnType<typeof useSavedState>;
  selectRom: (bytes: Uint8Array) => void;
}

export function SnapshotError({ state, selectRom }: Props) {
  const [romFileError, setRomFileError] = useState<string | null>(null);
  return (
    <div role="alert" className="notice notice-error snapshot-error">
      {state.error}
      {state.needsRom && (
        <RomFilePicker label="Select required boot ROM" inputLabel="Required boot ROM file"
          expectedSize={state.expectedRomSize} onError={setRomFileError}
          onRom={(bytes) => { setRomFileError(null); selectRom(bytes); }} />
      )}
      {romFileError && <span>{romFileError}</span>}
      <button type="button" aria-label="Dismiss snapshot error" onClick={state.dismissError}>Dismiss</button>
    </div>
  );
}
