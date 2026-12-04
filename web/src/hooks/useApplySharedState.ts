import { useEffect, useRef, useState } from "react";
import { getBoardInfo } from "../boards";
import type { Sample } from "../samples";
import type { SharedState } from "../share/link";
import type { SpeedTarget } from "../worker/protocol";

interface Loader {
  loadSampleById: (id: string) => Promise<Sample | false>;
  loadFile: (bytes: Uint8Array, name: string) => void;
}

interface Emulator {
  wasmReady: boolean;
  setTargetSpeed: (speed: SpeedTarget) => void;
}

interface Notice {
  kind: "info" | "error";
  message: string;
}

export function useApplySharedState(
  state: SharedState | undefined,
  emu: Emulator,
  loader: Loader,
) {
  const applied = useRef(false);
  // Tracks the component rather than one effect run: dependency changes
  // re-run the effect after the async sample load started, and `applied`
  // makes that re-run a no-op, so a per-run flag would drop the notice.
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const [notice, setNotice] = useState<Notice | null>(null);
  const { wasmReady, setTargetSpeed } = emu;
  const { loadSampleById, loadFile } = loader;

  useEffect(() => {
    if (!state || !wasmReady || applied.current) return;
    applied.current = true;
    const board = getBoardInfo(state.board).displayName;
    const speed = state.speed === undefined
      ? ""
      : `, speed ${state.speed === "unlimited" ? "unlimited" : `${state.speed}x`}`;
    const show = (next: Notice) => {
      if (mounted.current) setNotice(next);
    };

    try {
      if (state.speed !== undefined) setTargetSpeed(state.speed);
      if (state.elf) {
        const { bytes, name } = state.elf;
        loadFile(bytes, name);
        show({
          kind: "info",
          message: `Opened from a shared link: ${board}, firmware ${name} ` +
            `(embedded in the link, ${(bytes.length / 1024).toFixed(1)} KB)` +
            `${speed}. Press Run to start.`,
        });
      } else if (state.sample) {
        const id = state.sample;
        void loadSampleById(id).then((found) => {
          show(found
            ? {
              kind: "info",
              message: `Opened from a shared link: ${board}, sample ` +
                `"${found.title}"${speed}. Press Run to start.`,
            }
            : {
              kind: "error",
              message: `The shared sample "${id}" is not available for ${board}.`,
            });
        }).catch((error) => {
          show({
            kind: "error",
            message: error instanceof Error ? error.message : String(error),
          });
        });
      } else {
        show({
          kind: "info",
          message: `Opened from a shared link: ${board}${speed}. Load firmware to start.`,
        });
      }
    } catch (error) {
      show({
        kind: "error",
        message: error instanceof Error ? error.message : String(error),
      });
    }
  }, [state, wasmReady, setTargetSpeed, loadSampleById, loadFile]);

  return { notice, dismiss: () => setNotice(null) };
}
