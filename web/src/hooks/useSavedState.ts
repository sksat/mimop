import { useCallback, useEffect, useState } from "react";
import type { Board } from "../wasm";
import { MAX_STATE_BYTES } from "../share/link";
import { RequiredBootRomError, requiredRomMismatch } from "../boot/requiredRom";
import { boardSoc } from "../boot/bootConfig";
import { peekStateEnvelope } from "../share/stateEnvelope";

export function stateFileName(board: Board, tick: number): string {
  return `${board}-tick${tick}.state`;
}

export function validateStateFile(bytes: Uint8Array): Board {
  if (bytes.length > MAX_STATE_BYTES) throw new Error("Snapshot exceeds the 8 MiB limit.");
  const header = peekStateEnvelope(bytes);
  if (header.decompressedLen > MAX_STATE_BYTES) throw new Error("Snapshot decompressed length exceeds the 8 MiB limit.");
  if (!header.board) throw new Error(`Unsupported snapshot board: ${header.stateId}.`);
  return header.board;
}

export function useSavedState(board: Board, saveState: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>, restoreState: (data: Uint8Array) => Promise<unknown>, bootRomSha?: string, restoreReady = true, switchBoard?: (board: Board, bytes: Uint8Array) => void) {
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState<{ bytes: Uint8Array; sha: string } | null>(null);
  useEffect(() => {
    if (!pending || !bootRomSha || !restoreReady) return;
    if (bootRomSha !== pending.sha) return;
    let active = true;
    void restoreState(pending.bytes).then(() => { if (active) { setPending(null); setError(null); } }).catch((cause) => { if (active) setError(cause instanceof Error ? cause.message : String(cause)); });
    return () => { active = false; };
  }, [pending, bootRomSha, restoreReady, restoreState]);
  const save = useCallback(async () => {
    try {
      if (!pending) setError(null);
      const { bytes, tick } = await saveState(true);
      const url = URL.createObjectURL(new Blob([Uint8Array.from(bytes)], { type: "application/octet-stream" }));
      const link = document.createElement("a");
      link.href = url;
      link.download = stateFileName(board, tick);
      link.click();
      setTimeout(() => URL.revokeObjectURL(url), 30_000);
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  }, [board, saveState, pending]);
  const load = useCallback(async (bytes: Uint8Array) => {
    try {
      setError(null);
      setPending(null);
      const target = validateStateFile(bytes);
      if (target !== board) {
        if (!switchBoard) throw new Error("Cannot switch boards for this snapshot.");
        switchBoard(target, bytes);
        return;
      }
      try { await restoreState(bytes); }
      catch (cause) {
        if (cause instanceof RequiredBootRomError) setPending({ bytes, sha: cause.requiredBootRom.sha256 });
        throw cause;
      }
    } catch (cause) { setError(cause instanceof Error ? cause.message : String(cause)); }
  }, [board, restoreState, switchBoard]);
  return { save, load, error: pending && bootRomSha && bootRomSha !== pending.sha ? requiredRomMismatch(pending.sha, bootRomSha) : error, needsRom: !!pending, expectedRomSize: boardSoc(board) === "rp2040" ? 16384 : 32768, dismissError: () => { setError(null); setPending(null); } };
}
