import { useCallback, useEffect, useRef, useState } from "react";
import { getBoardInfo, urlWithoutBoard } from "../boards";
import { flushSync } from "react-dom";
import type { Board } from "../wasm";
import type { SpeedTarget } from "../session/protocol";
import type { Sample } from "../samples";
import { shareState } from "../share/currentState";
import type { BootConfig, LiveBoot } from "../boot/bootConfig";
import {
  buildShareUrl,
  encodeShareFragment,
  ShareTooLargeError,
} from "../share/link";

export type FirmwareSource =
  | { kind: "sample"; sample: Sample }
  | { kind: "file"; name: string; bytes: Uint8Array }
  | null;

export type ShareStatus =
  | { kind: "idle" }
  | { kind: "copied"; url: string; description: string }
  | {
      kind: "too-large"; sizeBytes: number; limit: "raw" | "encoded"; field: "firmware" | "scenario" | "fragment" | "state";
      /** The part a retry leaves out; null when nothing left can shrink the link. */
      drop?: ShareablePart | null;
      include?: Record<ShareablePart, boolean>;
    }
  | { kind: "copy-failed"; url: string }
  | { kind: "error"; message: string };

export type ShareablePart = "firmware" | "scenario" | "state";

interface Options {
  arrangement?: import("../workbench/arrangement").Arrangement;
  board: Board;
  source: FirmwareSource;
  loaded: boolean;
  fileName: string | null;
  targetSpeed: SpeedTarget;
  scenarioSource: string;
  scenarioTouched: boolean;
  analog?: Map<number, number>;
  running?: boolean;
  scenarioRunning?: boolean;
  saveState?: (compressed: boolean) => Promise<{ bytes: Uint8Array; tick: number }>;
  liveBoot?: LiveBoot;
  bootConfig?: BootConfig;
  title?: string;
  seed?: string;
}

export function useShareLink({ arrangement, board, source, loaded, fileName, targetSpeed, scenarioSource, scenarioTouched, analog, running = false, scenarioRunning = false, saveState, liveBoot, bootConfig, title, seed }: Options) {
  const [status, setStatus] = useState<ShareStatus>({ kind: "idle" });
  const [scenarioChoice, setScenarioChoice] = useState<{ board: Board; value: boolean } | null>(null);
  const includeScenario = scenarioChoice?.board === board ? scenarioChoice.value : scenarioTouched;
  const setIncludeScenario = (value: boolean) => setScenarioChoice({ board, value });
  const [stateChoice, setIncludeState] = useState(false);
  const stateEnabled = loaded && !running && !scenarioRunning && !!saveState;
  // A choice made while sharing state was possible must not stick once the
  // checkbox is disabled, or every share would fail with no way to uncheck it.
  const includeState = stateChoice && stateEnabled;
  const previous = useRef({ board, source, loaded, fileName });
  useEffect(() => {
    const last = previous.current;
    if (last.board !== board || last.source !== source || last.loaded !== loaded || last.fileName !== fileName) {
      setStatus({ kind: "idle" });
      previous.current = { board, source, loaded, fileName };
    }
  }, [board, source, loaded, fileName]);
  const create = useCallback(async (includeFirmware: boolean, withScenario = includeScenario, withState = includeState) => {
    flushSync(() => setStatus({ kind: "idle" }));
    const state = shareState({
      board, title, source, loaded, fileName, arrangement, targetSpeed, seed,
      scenario: withScenario ? scenarioSource : undefined, analog: withState ? undefined : analog, liveBoot, bootConfig,
    }, includeFirmware);
    let savedTick: number | undefined;
    const firmware = state.sample && source?.kind === "sample" ? `sample ${source.sample.title}`
      : state.elf ? `firmware ${state.elf.name}` : "no firmware";
    try {
      if (withState && !stateEnabled) throw new Error("Pause a loaded emulator before sharing a snapshot.");
      if (withState && stateEnabled && saveState) {
        const saved = await saveState(false);
        state.v = 2;
        state.state = saved.bytes;
        delete state.components;
        delete state.mmio;
        delete state.boot;
        delete state.rom;
        savedTick = saved.tick;
      }
      const url = buildShareUrl(urlWithoutBoard(location.href), await encodeShareFragment(state));
      try {
        if (!navigator.clipboard?.writeText) throw new Error("Clipboard unavailable");
        await navigator.clipboard.writeText(url);
        setStatus({ kind: "copied", url, description: `${getBoardInfo(board).displayName}, ${firmware}${savedTick !== undefined ? `, snapshot at tick ${savedTick.toLocaleString("en-US")}` : ""}${state.scn ? ", scenario" : ""}${state.adc ? ", analog inputs" : ""}, speed ${targetSpeed === "unlimited" ? "Max" : `${targetSpeed}x`}` });
      } catch {
        setStatus({ kind: "copy-failed", url });
      }
    } catch (error) {
      if (error instanceof ShareTooLargeError) {
        // Keep the requested state when possible: drop firmware provenance
        // first, then state, then scenario. Retries never re-add dropped parts.
        const include = { firmware: includeFirmware, scenario: withScenario, state: withState };
        const drop: ShareablePart | null = error.field !== "fragment" ? error.field
          : state.elf ? "firmware" : state.state ? "state" : state.scn ? "scenario" : null;
        setStatus({ kind: "too-large", sizeBytes: error.sizeBytes, limit: error.limit, field: error.field, drop, include });
      } else {
        setStatus({
          kind: "error",
          message: error instanceof Error ? error.message : String(error),
        });
      }
    }
  }, [arrangement, board, source, loaded, fileName, targetSpeed, scenarioSource, includeScenario, analog, includeState, stateEnabled, saveState, liveBoot, bootConfig, title, seed]);

  return {
    status,
    share: () => create(true),
    shareWithoutFirmware: () => create(false),
    shareWithoutScenario: () => create(true, false),
    shareWithoutState: () => create(true, includeScenario, false),
    shareWithoutDropped: () => {
      if (status.kind !== "too-large" || !status.drop || !status.include) return;
      const keep = { ...status.include, [status.drop]: false };
      return create(keep.firmware, keep.scenario, keep.state);
    },
    hasScenario: scenarioSource.length > 0,
    includeScenario,
    setIncludeScenario,
    includeState,
    setIncludeState,
    stateEnabled,
    dismiss: () => setStatus({ kind: "idle" }),
  };
}
