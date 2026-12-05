import { useState } from "react";
import type { Board } from "../../wasm";
import { pinLabel } from "./pinLabel";
import { pinAriaLabel, pinEnabled, pinHandlers, type BoardInputProps } from "./pinInput";

export function PinInputList({ board, input }: { board: Board; input?: BoardInputProps }) {
  // The body mounts only while open: the drawing already carries every pin
  // label, and a second hidden copy would double each label in the DOM.
  const [open, setOpen] = useState(false);
  if (!input) return null;
  const pins = Array.from({ length: 64 }, (_, pin) => ({ pin, label: pinLabel(board, pin) }))
    .filter((item): item is { pin: number; label: string } => !!item.label && pinEnabled(input, item.pin));
  if (pins.length === 0) return null;
  return <details className="pin-input-list" open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>Drive pins{input.driven.size > 0 ? ` (${input.driven.size} held)` : ""}</summary>
    {open && <div className="pin-input-list-body">
      {!input.enabled && <p>{input.disabledReason ?? "Pins are unavailable"}</p>}
      <div className="pin-input-list-grid">
        {pins.map(({ pin, label }) => {
          const level = input.driven.get(pin);
          return <button key={pin} type="button" disabled={!input.enabled} aria-busy={input.pending?.has(pin) || undefined} aria-label={pinAriaLabel(label, level)} onClick={pinHandlers(input, pin).onClick}>
            {label} · {level === "high" ? "H" : level === "low" ? "L" : "released"}
          </button>;
        })}
      </div>
    </div>}
  </details>;
}
