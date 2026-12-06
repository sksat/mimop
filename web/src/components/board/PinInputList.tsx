import type { Board } from "../../wasm";
import { BOARD_ART_BUTTONS } from "../../boards";
import { pinLabel } from "./pinLabel";
import { CollapsibleInputList } from "./CollapsibleInputList";
import { pinAriaLabel, pinEnabled, pinHandlers, type BoardInputProps } from "./pinInput";

export function PinInputList({ board, input }: { board: Board; input?: BoardInputProps }) {
  if (!input) return null;
  const artButtonPins = Object.values(BOARD_ART_BUTTONS[board] ?? {});
  const pins = Array.from({ length: 64 }, (_, pin) => ({ pin, label: pinLabel(board, pin) }))
    .filter((item): item is { pin: number; label: string } => !!item.label && pinEnabled(input, item.pin) && !artButtonPins.includes(item.pin));
  if (pins.length === 0) return null;
  return <CollapsibleInputList summary={`Drive pins${input.driven.size > 0 ? ` (${input.driven.size} held)` : ""}`} enabled={input.enabled} disabledReason={input.disabledReason}>
    <div className="pin-input-list-grid">
      {pins.map(({ pin, label }) => {
        const level = input.driven.get(pin);
        return <button key={pin} type="button" disabled={!input.enabled} aria-busy={input.pending?.has(pin) || undefined} aria-label={pinAriaLabel(label, level)} onClick={pinHandlers(input, pin).onClick}>
          {label} · {level === "high" ? "H" : level === "low" ? "L" : "released"}
        </button>;
      })}
    </div>
  </CollapsibleInputList>;
}
