import { useEffect, useMemo, useRef, useState } from "react";
import type { Board } from "../wasm";
import type { RecordingState } from "../recording/log";
import { exportBlockReason } from "../recording/log";
import { describeAction } from "../recording/describe";
import { formatTick, toInputScriptToml, toScenarioTs } from "../recording/export";
import { pinLabel } from "@sksat/mimop-component-view";
import { MomentaryButton } from "./MomentaryButton";
import { BOARD_ART_BUTTONS } from "../boards";
import type { LiveBoot } from "../boot/bootConfig";

interface Props {
  board: Board;
  recording: RecordingState;
  sysClkHz: number;
  endTick: number;
  buttons: string[];
  enabled: boolean;
  disabledReason?: string;
  running?: boolean;
  liveBoot?: LiveBoot;
  onButton: (name: string, pressed: boolean) => void;
  onOpenScenario?: (source: string) => void;
}

function statusText(recording: RecordingState): string {
  if (recording.truncated) return "Recording truncated";
  if (recording.status === "joined") return exportBlockReason(recording)!;
  if (recording.status === "invalid") return recording.reason ?? "Recording invalid";
  if (recording.status === "recording") return "Recording since load";
  return "Load firmware to record inputs";
}

export function RecordedInputs({
  board, recording, sysClkHz, endTick, buttons, enabled, disabledReason, running = false, liveBoot, onButton, onOpenScenario,
}: Props) {
  const [message, setMessage] = useState("");
  const list = useRef<HTMLDetailsElement>(null);
  useEffect(() => {
    // The list covers the terminal, so it closes like the other popups.
    function outside(event: PointerEvent) {
      if (list.current?.open && !list.current.contains(event.target as Node)) list.current.open = false;
    }
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, []);
  const artButtons = BOARD_ART_BUTTONS[board] ?? {};
  const panelButtons = buttons.filter((name) => !Object.hasOwn(artButtons, name));
  const reason = running ? "Pause to export the recording" : exportBlockReason(recording);
  const toml = () => toInputScriptToml(recording.entries, { board, endTick, sysClkHz, liveBoot });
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
  const hasUsb = useMemo(() => recording.entries.some(e => e.action.kind.startsWith("usb_")), [recording.entries]);
  const openScenario = () => onOpenScenario?.(toScenarioTs(recording.entries, {
    board,
    sysClkHz,
    endTick,
    liveBoot,
    pinLabel: (pin) => pinLabel(board, pin),
  }));

  if (recording.status === "joined" && !panelButtons.length) return null;
  return (
    <section className="recorded-inputs" aria-label="Recorded inputs">
      <details ref={list}>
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
              <button type="button" disabled={!!reason || sysClkHz <= 0 || hasUsb}
                title={hasUsb ? "Use the input file for USB replay" : undefined} onClick={openScenario}>
                Open as scenario
              </button>
            )}
          </div>
          {message && <p role="status">{message}</p>}
          {panelButtons.length > 0 && (
            <div role="group" aria-label="Board buttons">
              {panelButtons.map((name) => (
                <MomentaryButton key={name} name={name} disabledReason={disabledReason} enabled={enabled} onButton={onButton} />
              ))}
            </div>
          )}
        </div>
      </details>
    </section>
  );
}
