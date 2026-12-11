import { useCallback, useState } from "react";
import { getBoardInfo } from "../boards";
import type { Board } from "../wasm";
import { MAX_STATE_BYTES } from "../share/link";
import { peekStateEnvelope } from "../share/stateEnvelope";

export function stateFileName(board: Board, tick: number): string {
  return `${board}-tick${tick}.state`;
}

export function validateStateFile(bytes: Uint8Array, board: Board): void {
  if (bytes.length > MAX_STATE_BYTES) throw new Error("State file exceeds the 8 MiB limit.");
  const header = peekStateEnvelope(bytes);
  if (header.decompressedLen > MAX_STATE_BYTES) throw new Error("State decompressed length exceeds the 8 MiB limit.");
  if (header.board !== board) {
    const savedBoard = header.board ? getBoardInfo(header.board).displayName : header.stateId;
    throw new Error(`This state was saved on ${savedBoard}; switch the board to ${savedBoard} to load it. Current board: ${getBoardInfo(board).displayName}.`);
  }
}

export function useSavedState(board: Board, saveState: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>, restoreState: (data: Uint8Array) => Promise<unknown>) {
  const [error, setError] = useState<string | null>(null);
  const save = useCallback(async () => {
    try {
      setError(null);
      const { bytes, tick } = await saveState(true);
      const url = URL.createObjectURL(new Blob([Uint8Array.from(bytes)], { type: "application/octet-stream" }));
      const link = document.createElement("a");
      link.href = url;
      link.download = stateFileName(board, tick);
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 30_000);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  }, [board, saveState]);
  const load = useCallback(async (file: File) => {
    try {
      setError(null);
      if (file.size > MAX_STATE_BYTES) throw new Error("State file exceeds the 8 MiB limit.");
      const bytes = new Uint8Array(await file.arrayBuffer());
      validateStateFile(bytes, board);
      await restoreState(bytes);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  }, [board, restoreState]);
  return { save, load, error, dismissError: () => setError(null) };
}
