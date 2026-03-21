import type { Board } from "../../wasm";
import { BOARDS } from "../../boards";

interface BoardSelectorProps {
  board: Board;
  onChange: (board: Board) => void;
  disabled: boolean;
}

export function BoardSelector({ board, onChange, disabled }: BoardSelectorProps) {
  return (
    <select
      className="speed-select"
      value={board}
      onChange={(e) => onChange(e.target.value as Board)}
      disabled={disabled}
      aria-label="Select board"
    >
      {BOARDS.map((b) => (
        <option key={b.id} value={b.id}>
          {b.displayName}
        </option>
      ))}
    </select>
  );
}
