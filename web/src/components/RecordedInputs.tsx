import { useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import type { RecordingState } from "../recording/log";
import { exportBlockReason } from "../recording/log";
import { describeAction } from "../recording/describe";
import { formatTick, toInputScriptToml, toScenarioTs } from "../recording/export";
import { pinLabel } from "./board/pinLabel";

interface Props {
  board: Board;
  recording: RecordingState;
  sysClkHz: number;
  endTick: number;
  buttons: string[];
  enabled: boolean;
  running?: boolean;
  onButton: (name: string, pressed: boolean) => void;
  onOpenScenario?: (source: string) => void;
}

function statusText(recording: RecordingState): string {
  if (recording.truncated) return "Recording truncated";
  if (recording.status === "invalid") return recording.reason ?? "Recording invalid";
  if (recording.status === "recording") return "Recording since load";
  return "Load firmware to record inputs";
}

function MomentaryButton({ name, enabled, onButton }: {
  name: string;
  enabled: boolean;
  onButton: Props["onButton"];
}) {
  const down = useRef(false);
  useEffect(() => {
    if (!enabled && down.current) {
      down.current = false;
      onButton(name, false);
    }
  }, [enabled, name, onButton]);
  const set = (pressed: boolean) => {
    if (pressed && (!enabled || down.current)) return;
    if (!pressed && !down.current) return;
    down.current = pressed;
    onButton(name, pressed);
  };
  return (
    <button
      type="button"
      disabled={!enabled}
      onPointerDown={() => set(true)}
      onPointerUp={() => set(false)}
      onPointerLeave={() => set(false)}
      onKeyDown={(event) => {
        if (event.key === " " || event.key === "Enter") {
          event.preventDefault();
          set(true);
        }
      }}
      onKeyUp={(event) => {
        if (event.key === " " || event.key === "Enter") set(false);
      }}
      onBlur={() => set(false)}
    >
      {name}
    </button>
  );
}

export function RecordedInputs({
  board, recording, sysClkHz, endTick, buttons, enabled, running = false, onButton, onOpenScenario,
}: Props) {
  const [message, setMessage] = useState("");
  const reason = running ? "Pause to export the recording" : exportBlockReason(recording);
  const toml = () => toInputScriptToml(recording.entries, { board, endTick, sysClkHz });
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(toml());
      setMessage("Copied TOML");
    } catch {
      setMessage("Could not copy TOML. Use Download .toml instead.");
    }
  };
  const download = () => {
    const url = URL.createObjectURL(new Blob([toml()], { type: "application/toml" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${board}-inputs.toml`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 0);
  };
  const openScenario = () => onOpenScenario?.(toScenarioTs(recording.entries, {
    board,
    sysClkHz,
    endTick,
    pinLabel: (pin) => pinLabel(board, pin),
  }));

  return (
    <section className="recorded-inputs" aria-label="Recorded inputs">
      <details>
        <summary>Recorded inputs ({recording.entries.length}){recording.truncated ? " · truncated" : recording.status === "recording" ? " · recording" : recording.status === "invalid" ? " · invalid" : ""}</summary>
        <div className="recorded-inputs-body">
          <p>{statusText(recording)}</p>
          {recording.entries.length > 200 && (
            <p>Showing last 200 of {recording.entries.length} inputs</p>
          )}
          <table>
            <thead>
              <tr><th>Tick</th><th>Time</th><th>Action</th></tr>
            </thead>
            <tbody>
              {recording.entries.slice(-200).map((entry, i) => (
                <tr key={`${entry.tick}-${i}`}>
                  <td>{entry.tick}</td>
                  <td>{sysClkHz > 0 ? formatTick(entry.tick, sysClkHz) : "—"}</td>
                  <td>{describeAction(entry.action, board)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {reason && (running || recording.status !== "invalid") && <p>{reason}</p>}
          <div className="recorded-inputs-actions">
            <button type="button" disabled={!!reason} onClick={() => void copy()}>
              Copy TOML
            </button>
            <button type="button" disabled={!!reason} onClick={download}>
              Download .toml
            </button>
            {onOpenScenario && (
              <button type="button" disabled={!!reason || sysClkHz <= 0} onClick={openScenario}>
                Open as scenario
              </button>
            )}
          </div>
          {message && <p role="status">{message}</p>}
          {buttons.length > 0 && (
            <div role="group" aria-label="Board buttons">
              {buttons.map((name) => (
                <MomentaryButton key={name} name={name} enabled={enabled} onButton={onButton} />
              ))}
            </div>
          )}
        </div>
      </details>
    </section>
  );
}
