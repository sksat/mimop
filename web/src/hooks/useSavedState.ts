import { useCallback, useEffect, useState } from "react";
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

export function useSavedState(board: Board, saveState: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>, restoreState: (data: Uint8Array) => Promise<unknown>, bootRomSha?: string, restoreReady = true, selectRom?: (bytes: Uint8Array) => void) {
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<{ bytes: Uint8Array; sha: string } | null>(null);
  useEffect(() => {
    if (!pending || !bootRomSha?.startsWith(pending.sha) || !restoreReady) return;
    let active = true;
    void restoreState(pending.bytes).then(() => { if (active) { setPending(null); setError(null); } }).catch((cause) => { if (active) setError(cause instanceof Error ? cause.message : String(cause)); });
    return () => { active = false; };
  }, [pending, bootRomSha, restoreReady, restoreState]);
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
      setPending(null);
      if (file.size > MAX_STATE_BYTES) throw new Error("State file exceeds the 8 MiB limit.");
      const bytes = new Uint8Array(await file.arrayBuffer());
      validateStateFile(bytes, board);
      try { await restoreState(bytes); }
      catch (cause) {
        const message = cause instanceof Error ? cause.message : String(cause);
        const sha = /boot ROM ([0-9a-f]{12})/.exec(message)?.[1];
        if (sha) setPending({ bytes, sha: sha });
        throw cause;
      }
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  }, [board, restoreState]);
  return { save, load, error, needsRom: !!pending, selectRom, dismissError: () => { setError(null); setPending(null); } };
}
