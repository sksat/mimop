import { useCallback, useState } from "react";
import type { Board } from "../wasm";
import type { SpeedTarget } from "../worker/protocol";
import type { Sample } from "../samples";
import {
  buildShareUrl,
  encodeShareFragment,
  ShareTooLargeError,
  type SharedState,
} from "../share/link";

export type FirmwareSource =
  | { kind: "sample"; sample: Sample }
  | { kind: "file"; name: string; bytes: Uint8Array }
  | null;

export type ShareStatus =
  | { kind: "idle" }
  | { kind: "copied"; url: string }
  | { kind: "too-large"; sizeBytes: number }
  | { kind: "copy-failed"; url: string }
  | { kind: "error"; message: string };

interface Options {
  board: Board;
  source: FirmwareSource;
  loaded: boolean;
  fileName: string | null;
  targetSpeed: SpeedTarget;
}

export function useShareLink({ board, source, loaded, fileName, targetSpeed }: Options) {
  const [status, setStatus] = useState<ShareStatus>({ kind: "idle" });
  const create = useCallback(async (includeFirmware: boolean) => {
    const state: SharedState = { v: 1, board };
    if (targetSpeed !== "unlimited") state.speed = targetSpeed;
    if (includeFirmware && loaded && source) {
      if (source.kind === "sample" && source.sample.file === fileName) {
        state.sample = source.sample.id;
      }
      if (source.kind === "file" && source.name === fileName) {
        state.elf = { name: source.name, bytes: source.bytes };
      }
    }
    try {
      const url = buildShareUrl(location.href, await encodeShareFragment(state));
      try {
        if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
        await navigator.clipboard.writeText(url);
        setStatus({ kind: "copied", url });
      } catch {
        setStatus({ kind: "copy-failed", url });
      }
    } catch (error) {
      if (error instanceof ShareTooLargeError && source?.kind === "file") {
        setStatus({ kind: "too-large", sizeBytes: source.bytes.length });
      } else {
        setStatus({
          kind: "error",
          message: error instanceof Error ? error.message : String(error),
        });
      }
    }
  }, [board, source, loaded, fileName, targetSpeed]);

  return {
    status,
    share: () => create(true),
    shareWithoutFirmware: () => create(false),
    dismiss: () => setStatus({ kind: "idle" }),
  };
}
