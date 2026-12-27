import { decodeFrames, FrameLog } from "../ethernet/frames";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { Board } from "../wasm";
import type { InputCapabilities } from "../recording/types";
import { initialRecording, recordingReducer } from "../recording/log";
import type { BoardInputAction } from "../worker/protocol";
import type { DriveLevel } from "../components/board/pinInput";
import type {
  GpioSnapshot,
  LedRgb,
  SpeedTarget,
  WorkerCommand,
  WorkerEvent,
} from "../worker/protocol";
import EmulatorWorker from "../worker/emulator.worker?worker";
import { deriveEmulatorUiState } from "./emulatorUiState";
import { initialScenarioClientState, scenarioClientReducer, scenarioIsBusy, scenarioMessageAccepted, type ScenarioClientAction } from "./scenarioClient";
import { firmwareLoadError, type MmioPolicy } from "../boot/bootConfig";
import { useBootChannel } from "./useBootChannel";
import { RequiredBootRomError } from "../boot/requiredRom";
import type { BootSession } from "./useBootSettings";

export function useEmulatorWorker(board: Board, bootSession?: BootSession) {
  const bootSessionRef = useRef(bootSession);
  useEffect(() => { bootSessionRef.current = bootSession; }, [bootSession]);
  const [workerGeneration, setWorkerGeneration] = useState(0);
  const [inputCaps, setInputCaps] = useState<InputCapabilities | undefined>();
  const [recording, dispatchRecording] = useState(initialRecording);
  const [pendingDrives, setPendingDrives] = useState<Map<number, DriveLevel>>(() => new Map());
  const pendingDrivesRef = useRef(new Map<number, DriveLevel>());
  const [pendingAnalog, setPendingAnalog] = useState<Map<number, number>>(() => new Map());
  const pendingAnalogRef = useRef(new Map<number, number>());
  const [pendingEthernet, setPendingEthernet] = useState(false);
  const pendingCable = useRef<boolean | null>(null);
  const [log] = useState(() => new FrameLog());
  const [capture, setCapture] = useState(() => log.snapshot());
  const clearCapture = useCallback(() => {
    log.clear();
    setCapture(log.snapshot());
  }, [log]);
  const clearPendingDrives = () => {
    pendingCable.current = null;
    setPendingEthernet(false);
    pendingDrivesRef.current.clear();
    pendingAnalogRef.current.clear();
    setPendingDrives(new Map());
    setPendingAnalog(new Map());
  };
  const [recordingBoard, setRecordingBoard] = useState(board);
  const record = (event: Parameters<typeof recordingReducer>[1]) => dispatchRecording((state) => recordingReducer(state, event));
  const [scenarioState, setScenarioState] = useState(initialScenarioClientState);
  const scenarioStateRef = useRef(initialScenarioClientState);
  const dispatchScenario = (action: ScenarioClientAction) => {
    const previous = scenarioStateRef.current;
    const next = scenarioClientReducer(previous, action);
    scenarioStateRef.current = next;
    if (next !== previous) setScenarioState(next);
    return next !== previous;
  };
  const scenarioBusy = () => scenarioIsBusy(scenarioStateRef.current.status);
  const scenarioStopTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const compileRequestRef = useRef(0);
  const lastGoodLoadRef = useRef<{ data: Uint8Array; name: string } | null>(null);
  const loadKindRef = useRef<"load" | "reset" | "recovery" | null>(null);
  const recoveringRef = useRef(false);
  const clearScenarioStopTimer = () => {
    if (scenarioStopTimerRef.current !== null) {
      clearTimeout(scenarioStopTimerRef.current);
    }
    scenarioStopTimerRef.current = null;
  };
  const [wasmReady, setWasmReady] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const firmwareLoadedRef = useRef(false);
  const [resetAvailable, setResetAvailable] = useState(false);
  const saveRequestRef = useRef(0);
  const pendingSavesRef = useRef(new Map<number, { resolve: (value: { bytes: Uint8Array; tick: number }) => void; reject: (error: Error) => void }>());
  // Recovery after a fatal scenario reloads lastGoodLoadRef, so it must
  // follow the firmware a restore attached (or forget firmware it did not).
  const pendingRestoreFirmwareRef = useRef<{ data: Uint8Array; name: string } | null>(null);
  const pendingRestoreRef = useRef<{ resolve: (value: { firmware: string | null; tick: number }) => void; reject: (error: Error) => void } | null>(null);
  const [loading, setLoading] = useState(false);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [loadErrorKind, setLoadErrorKind] = useState<"read" | "load" | null>(null);
  const [sampleError, setSampleError] = useState<string | null>(null);
  const [fileName, setFileName] = useState<string | null>(null);
  const samplePreviousRef = useRef<{
    loaded: boolean;
    fileName: string | null;
  } | null>(null);
  const lastLoadRef = useRef<{ data: Uint8Array; name: string } | null>(null);
  const loadingRef = useRef(false);
  const loadInProgressRef = useRef(false);
  const [loadInProgress, setLoadInProgress] = useState(false);
  const setLoadBusy = useCallback((value: boolean) => {
    loadInProgressRef.current = value;
    setLoadInProgress(value);
  }, []);
  const [running, setRunning] = useState(false);
  const [halted, setHalted] = useState(false);
  const [haltReason, setHaltReason] = useState<string | undefined>(undefined);
  const [tick, setTick] = useState(0);
  const [sysClkHz, setSysClkHz] = useState(125_000_000);
  const [speed, setSpeed] = useState<number | undefined>(undefined);
  const [targetSpeed, setTargetSpeedState] = useState<SpeedTarget>("unlimited");
  /**
   * WF-D: one discrete `useState` per UART port, deliberately not a
   * `Record<number, string>` or a single array in state.
   *
   * A record/array would be replaced wholesale on every append, so a
   * byte arriving on UART1 would hand UART0's terminal a new prop
   * identity too and re-render it. With separate slots the untouched
   * port's string is referentially identical across the update, which
   * is what lets the memoised `UartTerminal` skip the render.
   *
   * The slot count is `MAX_UART_PORTS`; `boards.test.ts` pins
   * `BOARD_UART_PORTS` below it so no board can ask for a port that has
   * nowhere to land.
   */
  const [uart0Output, setUart0Output] = useState("");
  const [uart1Output, setUart1Output] = useState("");
  const [uart2Output, setUart2Output] = useState("");
  const [uartEpoch, setUartEpoch] = useState(0);
  const [rttOutput, setRttOutput] = useState("");
  const [hasDefmt, setHasDefmt] = useState(false);
  const [rttAvailable, setRttAvailable] = useState<boolean | null>(null);
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
  const [ledMask, setLedMask] = useState<number>();
  const [ledRgb, setLedRgb] = useState<LedRgb | undefined>(undefined);
  /**
   * UI-6: latest GPIO output snapshot, updated on every `state` /
   * `step_done` event. Feeds `BoardRenderer` so pin labels overlay
   * live output-high / output-enable state.
   */
  const [gpio, setGpio] = useState<GpioSnapshot | undefined>(undefined);
  const [warning, setWarningState] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  /**
   * UI-7 follow-up: warnings auto-dismiss after 5 s so the banner
   * always reflects the most recent operation. A fresh warning cancels
   * any pending clear and starts a new 5 s window. Explicit clears
   * (loadElf, dismissWarning, unmount) also cancel the timer.
   */
  const warningTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const clearWarningTimer = useCallback(() => {
    if (warningTimerRef.current !== null) {
      clearTimeout(warningTimerRef.current);
      warningTimerRef.current = null;
    }
  }, []);
  const setWarning = useCallback(
    (message: string | null) => {
      clearWarningTimer();
      setWarningState(message);
      if (message !== null) {
        warningTimerRef.current = setTimeout(() => {
          warningTimerRef.current = null;
          setWarningState(null);
        }, 5000);
      }
    },
    [clearWarningTimer],
  );
  const dismissWarning = useCallback(() => {
    clearWarningTimer();
    setWarningState(null);
  }, [clearWarningTimer]);
  useEffect(
    () => () => {
      clearWarningTimer();
    },
    [clearWarningTimer],
  );
  /**
   * UI-5: latest integrated debug snapshot envelope (raw JSON string).
   * Kept unparsed here so the hook stays cheap; the DebugDrawer lazily
   * parses it when the user has the panel open.
   */
  const [debugSnapshotRaw, setDebugSnapshotRaw] = useState<string | null>(
    null,
  );

  /**
   * WF-D: port-indexed view of the discrete per-port state. `port` is
   * the index, so `uartOutputs[1]` is UART1 regardless of which ports
   * the current board exposes; a board without UART1 simply never
   * produces events for that slot and it stays `""`.
   *
   * Memoised so the array identity only changes when one of the strings
   * does — a consumer that spreads it into a dependency list does not
   * re-run on every unrelated state update of the hook.
   */
  const uartOutputs = useMemo<readonly string[]>(
    () => [uart0Output, uart1Output, uart2Output],
    [uart0Output, uart1Output, uart2Output],
  );

  /**
   * WF-D: route one `uart` event to its port's state slot.
   *
   * The `default` arm warns instead of dropping quietly. It is
   * unreachable while the worker only drains `BOARD_UART_PORTS` (all
   * entries `< MAX_UART_PORTS`), but "device output disappeared" is the
   * single hardest symptom to diagnose from a screenshot, so the one
   * case that could cause it says so on the console.
   */
  const appendUartOutput = useCallback((port: number, data: string) => {
    switch (port) {
      case 0:
        setUart0Output((prev) => prev + data);
        break;
      case 1:
        setUart1Output((prev) => prev + data);
        break;
      case 2:
        setUart2Output((prev) => prev + data);
        break;
      default:
        console.warn(
          `useEmulatorWorker: dropped ${data.length} B of UART output for unhandled port ${port}`,
        );
    }
  }, []);

  /**
   * WF-D: clear every port's terminal. Used by `loadElf` — the previous
   * firmware's output must not bleed into the next one on any port, the
   * mirror image of the worker's `discardAllUartTx()` / RX-queue reset.
   */
  const resetSessionOutput = useCallback(() => {
    clearCapture();
    setUart0Output("");
    setUart1Output("");
    setUart2Output("");
  }, [clearCapture]);

  /**
   * WF-G: the UART generation this hook expects to see on `uart` events.
   *
   * `loadElf` clears the terminals synchronously and then posts
   * `load_elf`, but events the worker had already posted are still in
   * flight and land *after* that clear — appending the old firmware's
   * tail to a terminal the user just watched empty. Incrementing here
   * and dropping any event tagged with a smaller generation closes that
   * window without needing an ack round trip: the worker bumps its own
   * counter unconditionally on every `load_elf` command it receives, so
   * the two stay in step even when the load itself fails.
   *
   * Reset to 0 when the worker is (re)created — a fresh worker starts
   * counting from 0, and a carried-over expectation would discard every
   * byte the new board ever produces. The reset alone would let the old
   * worker's in-flight epoch-0 events through again; WF-H's worker
   * identity check at the top of `onmessage` is what rejects those.
   */
  const uartEpochRef = useRef(0);

  const workerRef = useRef<InstanceType<typeof EmulatorWorker> | null>(null);

  function send(cmd: WorkerCommand) {
    workerRef.current?.postMessage(cmd);
  }
  const boot = useBootChannel(send, bootSessionRef);
  const { bootConfig, bootConfigReady, bootSettingBusy, liveBoot, mmioWarnings, bootNotice, clearReady, clearWarnings } = boot;
  // The worker message handler outlives renders, so it reads the config through a ref.
  const bootRomConfiguredRef = useRef(false);
  useEffect(() => { bootRomConfiguredRef.current = bootConfig.bootRom !== null; }, [bootConfig.bootRom]);

  const forceStopScenario = useCallback((fatalEvent?: Extract<WorkerEvent, { type: "scenario_fatal" }>) => {
    clearScenarioStopTimer();
    workerRef.current?.terminate();
    workerRef.current = null;
    recoveringRef.current = true;
    dispatchScenario(fatalEvent
      ? { type: "message", event: fatalEvent, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current }
      : { type: "force_stop" });
    setLoaded(false);
    firmwareLoadedRef.current = false;
    clearReady();
    setInputCaps(undefined);
    dispatchRecording(initialRecording());
    clearPendingDrives();
    setLoading(true);
    setRunning(false);
    setTick(0);
    uartEpochRef.current = 0;
    setUartEpoch(0);
    resetSessionOutput();
    setRttOutput("");
    setWorkerGeneration((n) => n + 1);
  }, [resetSessionOutput, clearReady]);

  useEffect(() => {
    clearScenarioStopTimer();
    lastGoodLoadRef.current = null;
    loadKindRef.current = null;
    recoveringRef.current = false;
    pendingDrivesRef.current.clear();
    pendingAnalogRef.current.clear();
  }, [board]);

  const beginReload = useCallback(() => {
    setLoadBusy(true);
    loadingRef.current = true;
    loadKindRef.current = "reset";
    setLoading(true);
    setLoaded(false);
    setLoadError(null);
    setLoadErrorKind(null);
    setRunning(false);
    setHalted(false);
    setHaltReason(undefined);
    setTick(0);
    uartEpochRef.current += 1;
    setUartEpoch(uartEpochRef.current);
    resetSessionOutput();
    setRttOutput("");
    setHasDefmt(false);
    setRttAvailable(null);
    setDebugSnapshotRaw(null);
    setGpio(undefined);
    clearWarnings();
    setWarning(null);
    setError(null);
  }, [setLoadBusy, resetSessionOutput, setWarning, clearWarnings]);

  useEffect(() => {
    const worker = new EmulatorWorker();
    const pendingSaves = pendingSavesRef.current;
    workerRef.current = worker;
    // WF-G: a new worker's UART generation starts at 0 (see uartEpochRef).
    uartEpochRef.current = 0;

    worker.onmessage = (e: MessageEvent<WorkerEvent>) => {
      // WF-H: drop anything from a worker this hook has retired. A board
      // switch reruns this effect, and `terminate()` does not recall
      // messages the old worker already dispatched — so without this an
      // old epoch-0 `uart` event would pass the (just reset) epoch check
      // and land in the new board's terminal, and `rtt` / `ready` /
      // `error` etc. have no epoch to check at all. Identity against
      // `workerRef` covers every event type at once, and unmount (which
      // nulls the ref) as well.
      if (workerRef.current !== worker) return;
      const event = e.data;
      switch (event.type) {
        case "ready":
          clearCapture();
          clearPendingDrives();
          setRecordingBoard(board);
          setInputCaps(undefined);
          dispatchRecording(initialRecording());
          send({ type: "init", board });
          break;
        case "init_done":
          boot.init(board);
          setInputCaps(event.inputs);
          if (!recoveringRef.current) {
            dispatchScenario({ type: "init" });
          }
          setSysClkHz(event.sysClkHz);
          setWasmReady(true);
          if (recoveringRef.current) {
            recoveringRef.current = false;
            if (lastGoodLoadRef.current) {
              uartEpochRef.current = 1;
              setUartEpoch(1);
              loadKindRef.current = "recovery";
              // A failed reload must surface as a load error, not leave
              // the workbench in Loading.
              loadingRef.current = true;
              send({ type: "load_elf", data: lastGoodLoadRef.current.data, name: lastGoodLoadRef.current.name });
            } else {
              setLoading(false);
            }
          }
          break;
        case "boot_config": {
          // Init and replay acks can precede the recovery load's UART epoch.
          if (event.epoch !== undefined && event.epoch < uartEpochRef.current && !boot.expectsReplayAck()) break;
          if (boot.acceptConfig(event, firmwareLoadedRef.current && !!lastGoodLoadRef.current)) beginReload();
          break;
        }
        case "bus_devices":
          if (event.epoch >= uartEpochRef.current) boot.acceptDevices(event);
          break;
        case "mmio_warnings":
          if (event.epoch < uartEpochRef.current) break;
          boot.acceptWarnings(event);
          break;
        case "load_done":
          firmwareLoadedRef.current = true;
          clearWarnings();
          setResetAvailable(true);
          setLoadBusy(false);
          if (loadKindRef.current === "load" && lastLoadRef.current) lastGoodLoadRef.current = lastLoadRef.current;
          // A result describes the board it ran on; after a load or reset
          // it no longer does. Recovery keeps the forced-stop message.
          if (loadKindRef.current !== "recovery") {
            dispatchScenario({ type: "load" });
          }
          loadKindRef.current = null;
          setRttAvailable(event.rtt);
          loadingRef.current = false;
          setLoading(false);
          setLoadError(null);
          setLoadErrorKind(null);
          setLoaded(true);
          setRunning(false);
          setTick(0);
          setWarning(null);
          setError(null);
          break;
        case "state_saved": {
          const request = pendingSavesRef.current.get(event.requestId);
          pendingSavesRef.current.delete(event.requestId);
          request?.resolve({ bytes: event.bytes, tick: event.tick });
          break;
        }
        case "state_error": {
          const failure = event.requiredBootRom ? new RequiredBootRomError(event.message, event.requiredBootRom) : new Error(event.message);
          if (event.requestId !== undefined) {
            pendingSavesRef.current.get(event.requestId)?.reject(failure);
            pendingSavesRef.current.delete(event.requestId);
          } else {
            const awaited = pendingRestoreRef.current !== null;
            pendingRestoreRef.current?.reject(failure);
            pendingRestoreRef.current = null;
            pendingRestoreFirmwareRef.current = null;
            if (!awaited) setError(event.message);
          }
          break;
        }
        case "state_restored":
          firmwareLoadedRef.current = true;
          boot.restoreAcknowledged();
          clearWarnings();
          lastGoodLoadRef.current = event.firmware !== null ? pendingRestoreFirmwareRef.current : null;
          pendingRestoreFirmwareRef.current = null;
          uartEpochRef.current = event.epoch;
          setUartEpoch(event.epoch);
          resetSessionOutput();
          setRttOutput("");
          setHasDefmt(false);
          setRttAvailable(event.rtt);
          setLoaded(true);
          loadingRef.current = false;
          setLoading(false);
          setLoadBusy(false);
          setLoadError(null);
          setLoadErrorKind(null);
          setSampleError(null);
          setResetAvailable(event.firmware !== null);
          setFileName(event.firmware ?? `saved state (tick ${event.tick})`);
          setRunning(false);
          setTick(event.tick);
          setError(null);
          setDebugSnapshotRaw(null);
          dispatchScenario({ type: "load" });
          pendingRestoreRef.current?.resolve({ firmware: event.firmware, tick: event.tick });
          pendingRestoreRef.current = null;
          break;
        case "scenario_started":
          if (!dispatchScenario({ type: "message", event, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current })) break;
          uartEpochRef.current = event.epoch;
          setUartEpoch(event.epoch);
          resetSessionOutput();
          setRttOutput("");
          setTick(0);
          break;
        case "scenario_progress":
          if (!scenarioMessageAccepted(event, uartEpochRef.current)) break;
          setTick(event.tick);
          break;
        case "scenario_done":
          if (!dispatchScenario({ type: "message", event, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          setTick(event.tick);
          break;
        case "scenario_stopped":
          if (!dispatchScenario({ type: "message", event, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          if (event.epoch > uartEpochRef.current) {
            uartEpochRef.current = event.epoch;
            setUartEpoch(event.epoch);
            resetSessionOutput();
            setRttOutput("");
          }
          setTick(event.tick);
          break;
        case "scenario_compile_error":
        case "scenario_compiled":
        case "scenario_types":
          dispatchScenario({ type: "message", event, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current });
          break;
        case "scenario_error":
          if (!dispatchScenario({ type: "message", event, epoch: uartEpochRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          if (event.epoch > uartEpochRef.current) {
            uartEpochRef.current = event.epoch;
            setUartEpoch(event.epoch);
            resetSessionOutput();
            setRttOutput("");
          }
          break;
        case "scenario_fatal":
          forceStopScenario(event);
          break;
        case "warning":
          if (
            typeof event.epoch !== "number" ||
            event.epoch < uartEpochRef.current
          ) break;
          if (event.message.startsWith("board_input:")) clearPendingDrives();
          setWarning(event.message);
          break;
        case "ethernet_frames":
          if (event.epoch < uartEpochRef.current) break;
          log.append(decodeFrames(event.bytes));
          setCapture(log.snapshot());
          break;
        case "recording":
          if (event.epoch < uartEpochRef.current) break;
          clearPendingDrives();
          if (event.state === "fresh") record({ type: "fresh" });
          else record({ type: "invalid", reason: event.reason });
          break;
        case "input_applied":
          if (event.epoch < uartEpochRef.current) break;
          if (event.entry.action.kind === "ethernet" && pendingCable.current === event.entry.action.plugged) {
            pendingCable.current = null;
            setPendingEthernet(false);
          }
          if (event.entry.action.kind === "gpio" && pendingDrivesRef.current.get(event.entry.action.pin) === event.entry.action.level) {
            pendingDrivesRef.current.delete(event.entry.action.pin);
            setPendingDrives(new Map(pendingDrivesRef.current));
          }
          if (event.entry.action.kind === "adc" && pendingAnalogRef.current.get(event.entry.action.channel) === event.entry.action.millivolts) {
            pendingAnalogRef.current.delete(event.entry.action.channel);
            setPendingAnalog(new Map(pendingAnalogRef.current));
          }
          record({ type: "applied", entry: event.entry });
          break;
        case "host_drives":
          if (event.epoch < uartEpochRef.current) break;
          clearPendingDrives();
          record({ type: "host_drives", driven: event.driven, analog: event.analog, ethernet: event.ethernet });
          break;
        case "error":
          boot.acceptError(event.message);
          clearPendingDrives();
          if (loadingRef.current) {
            firmwareLoadedRef.current = false;
            setLoadBusy(false);
            loadingRef.current = false;
            setLoading(false);
            setLoaded(false);
            setLoadErrorKind("load");
            setLoadError(firmwareLoadError(lastLoadRef.current?.name ?? "firmware", event.message, bootRomConfiguredRef.current));
          } else {
            setError(event.message);
          }
          break;
        case "state":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
          setLedMask(event.ledMask);
          setHalted(event.halted);
          setHaltReason(event.haltReason);
          setRunning(event.running);
          if (event.speed !== undefined) {
            setSpeed(event.speed);
          }
          if (!event.running) {
            setSpeed(undefined);
          }
          setTargetSpeedState(event.targetSpeed);
          if (event.gpio !== undefined) setGpio(event.gpio);
          break;
        case "uart":
          // WF-G: drop bytes drained before the most recent load_elf —
          // they were in flight while `loadElf` cleared the terminals
          // and would otherwise reappear as the new firmware's first
          // output. See `uartEpochRef`.
          if (
            typeof event.epoch !== "number" ||
            event.epoch < uartEpochRef.current
          ) break;
          appendUartOutput(event.port, event.data);
          break;
        case "rtt":
          // Same WF-G guard as `uart`: a load or reset clears the RTT
          // pane, so output drained before it must not reappear.
          if (
            typeof event.epoch !== "number" ||
            event.epoch < uartEpochRef.current
          ) break;
          setRttOutput((prev) => prev + event.data);
          if (event.format === "defmt") setHasDefmt(true);
          break;
        case "step_done":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
          setLedMask(event.ledMask);
          setHalted(event.halted);
          setHaltReason(event.haltReason);
          if (event.gpio !== undefined) setGpio(event.gpio);
          break;
        case "debug_snapshot":
          // UI-5: keep the raw envelope string; DebugDrawer parses it.
          setDebugSnapshotRaw(event.data);
          break;
      }
    };

    return () => {
      for (const request of pendingSaves.values()) request.reject(new Error("Emulator worker stopped."));
      pendingSaves.clear();
      pendingRestoreRef.current?.reject(new Error("Emulator worker stopped."));
      pendingRestoreRef.current = null;
      clearScenarioStopTimer();
      workerRef.current = null;
      worker.terminate();
    };
  // The worker is intentionally recreated only for a board switch or forced recovery.
  // Boot callbacks use refs and state setters, so later renders do not require a new worker.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [board, workerGeneration, setWarning, appendUartOutput, setLoadBusy, resetSessionOutput, forceStopScenario, clearCapture, log]);

  const beginFileRead = useCallback(() => {
    if (loadInProgressRef.current || running || scenarioBusy()) return false;
    setLoadBusy(true);
    return true;
  }, [running, setLoadBusy]);

  const loadElf = useCallback((data: Uint8Array, name = "firmware") => {
    if (loadingRef.current || scenarioBusy()) return;
    setLoadBusy(true);
    samplePreviousRef.current = null;
    setSampleError(null);
    loadingRef.current = true;
    lastLoadRef.current = { data, name };
    loadKindRef.current = "load";
    setFileName(name);
    setLoading(true);
    setLoadError(null);
    setLoadErrorKind(null);
    setLoaded(false);
    firmwareLoadedRef.current = false;
    setRunning(false);
    setHalted(false);
    setHaltReason(undefined);
    setTick(0);
    // WF-G: close the previous UART generation before clearing, so any
    // event still in flight from it is recognisably stale on arrival.
    uartEpochRef.current += 1;
    setUartEpoch((epoch) => epoch + 1);
    resetSessionOutput();
    setRttOutput("");
    setHasDefmt(false);
    setRttAvailable(null);
    setWarning(null);
    setError(null);
    // UI-5 follow-up: discard the previous firmware's snapshot immediately
    // so the DebugDrawer never renders a stale envelope while the new ELF
    // is loading. A fresh envelope arrives right after `load_done` when a
    // subscription is active (see the worker's load_elf handler).
    setDebugSnapshotRaw(null);
    // UI-6: drop the previous firmware's GPIO snapshot immediately so the
    // BoardRenderer never paints stale pin state during the load window.
    // A fresh snapshot arrives with the initial `state` event that the
    // worker posts right after `load_done`.
    setGpio(undefined);
    send({ type: "load_elf", data, name });
  }, [setWarning, resetSessionOutput, setLoadBusy]);

  const reset = useCallback(() => {
    if (!loaded || !resetAvailable || loadInProgressRef.current || scenarioBusy()) return;
    beginReload();
    send({ type: "reset" });
  }, [loaded, resetAvailable, beginReload]);

  const saveState = useCallback((compressed: boolean) => new Promise<{ bytes: Uint8Array; tick: number }>((resolve, reject) => {
    if (!workerRef.current || !loaded || running || loadInProgressRef.current || scenarioBusy()) { reject(new Error("Pause a loaded emulator before saving state.")); return; }
    const requestId = ++saveRequestRef.current;
    pendingSavesRef.current.set(requestId, { resolve, reject });
    send({ type: "save_state", requestId, compressed });
  }), [loaded, running]);

  const restoreState = useCallback((data: Uint8Array, firmware?: { name: string; bytes: Uint8Array }) => new Promise<{ firmware: string | null; tick: number }>((resolve, reject) => {
    if (pendingRestoreRef.current) { reject(new Error("A state restore is already in progress.")); return; }
    if (!workerRef.current || running || loadInProgressRef.current || scenarioBusy()) { reject(new Error("Pause the emulator before loading state.")); return; }
    pendingRestoreRef.current = { resolve, reject };
    pendingRestoreFirmwareRef.current = firmware ? { data: firmware.bytes, name: firmware.name } : lastGoodLoadRef.current;
    send({ type: "restore_state", data, firmware });
  }), [running]);

  const bootChangeAllowed = (forRestore = false) => !running && !scenarioBusy() && !loadInProgressRef.current && (!loaded || resetAvailable || forRestore);
  const bootChangeRejected = () => setError("Pause firmware with Reset available before changing Boot & MMIO settings.");
  const setMmioPolicy = (policy: MmioPolicy) => { if (!boot.setMmioPolicy(policy, bootChangeAllowed())) bootChangeRejected(); };
  const setBootRom = (data: Uint8Array) => { if (!boot.setBootRom(data, bootChangeAllowed())) bootChangeRejected(); };
  const setBootRomForRestore = (data: Uint8Array) => { if (!boot.setBootRomForRestore(data, bootChangeAllowed(true))) bootChangeRejected(); };
  const clearBootRom = () => { if (!boot.clearBootRom(bootChangeAllowed())) bootChangeRejected(); };

  const retryLoad = useCallback(() => {
    const last = lastLoadRef.current;
    if (last && !loadInProgressRef.current && !scenarioBusy()) loadElf(last.data, last.name);
  }, [loadElf]);

  const dismissError = useCallback(() => setError(null), []);

  const beginSampleLoad = useCallback((name: string) => {
    if (loadInProgressRef.current || running || scenarioBusy()) return false;
    setLoadBusy(true);
    samplePreviousRef.current = { loaded, fileName };
    setSampleError(null);
    setFileName(name);
    setLoading(true);
    setLoadError(null);
    setLoadErrorKind(null);
    setLoaded(false);
    return true;
  }, [loaded, fileName, running, setLoadBusy]);

  const failSampleLoad = useCallback((
    name: string,
    title: string,
    message: string,
  ) => {
    setLoadBusy(false);
    const previous = samplePreviousRef.current;
    samplePreviousRef.current = null;
    const reason = message.replace(/\.+$/, "");
    if (previous?.loaded) {
      setFileName(previous.fileName);
      setLoaded(true);
      setLoading(false);
      setSampleError(
        `Could not load sample ${title}: ${reason}. ${previous.fileName} is still loaded.`,
      );
      return;
    }
    lastLoadRef.current = null;
    setFileName(name);
    setLoaded(false);
    setLoading(false);
    setLoadErrorKind("load");
    setLoadError(`${reason}.`);
  }, [setLoadBusy]);

  const dismissSampleError = useCallback(() => setSampleError(null), []);

  const failFileRead = useCallback((name: string, message: string) => {
    setLoadBusy(false);
    const reason = message.replace(/\.+$/, "");
    if (loaded && !loadingRef.current) {
      // The read failed before any load_elf was sent, so the worker
      // still holds the current firmware: keep it usable and report the
      // failure as a persistent (dismissable) error instead.
      setError(
        `Could not read ${name}: ${reason}. ${fileName} is still loaded; ` +
          "choose the file again to retry.",
      );
      return;
    }
    lastLoadRef.current = null;
    setFileName(name);
    setLoaded(false);
    setLoading(false);
    setLoadErrorKind("read");
    setLoadError(`Could not read ${name}: ${reason}.`);
  }, [loaded, fileName, setLoadBusy]);

  const run = useCallback(() => {
    if (!scenarioBusy()) send({ type: "run" });
  }, []);

  const pause = useCallback(() => {
    if (!scenarioBusy()) send({ type: "pause" });
  }, []);

  const step = useCallback(() => {
    if (!scenarioBusy()) send({ type: "step" });
  }, []);

  const setTargetSpeed = useCallback((target: SpeedTarget) => {
    setTargetSpeedState(target);
    send({ type: "set_speed", target });
  }, []);

  const subscribeDebugSnapshot = useCallback((intervalMs?: number) => {
    send({ type: "subscribe_debug_snapshot", intervalMs });
  }, []);

  const unsubscribeDebugSnapshot = useCallback(() => {
    send({ type: "unsubscribe_debug_snapshot" });
  }, []);

  const requestDebugSnapshot = useCallback(() => {
    send({ type: "request_debug_snapshot" });
  }, []);

  /**
   * UI-7: inject bytes into a virtual UART's RX FIFO.
   *
   * Strings are UTF-8 encoded here so the worker protocol stays
   * text-agnostic (see `WorkerCommand.push_uart_rx` in
   * `worker/protocol.ts`). `send()` already guards a stale worker via
   * the `workerRef` null check installed by the cleanup effect on
   * unmount — a call arriving after the component unmounted is a
   * silent no-op, not a `null.postMessage()` crash.
   */
  const pushUartRx = useCallback(
    (port: number, data: Uint8Array | string) => {
      const bytes =
        typeof data === "string" ? new TextEncoder().encode(data) : data;
      if (bytes.length === 0 || scenarioBusy()) return;
      send({ type: "push_uart_rx", port, data: bytes });
    },
    [],
  );

  const sendBoardInput = useCallback((action: BoardInputAction) => {
    if (action.kind === "gpio") {
      if (pendingDrivesRef.current.has(action.pin)) return;
      pendingDrivesRef.current.set(action.pin, action.level);
      setPendingDrives(new Map(pendingDrivesRef.current));
    }
    if (action.kind === "adc") {
      if (pendingAnalogRef.current.has(action.channel)) return;
      pendingAnalogRef.current.set(action.channel, action.millivolts);
      setPendingAnalog(new Map(pendingAnalogRef.current));
    }
    if (action.kind === "ethernet") {
      if (pendingCable.current !== null) return;
      pendingCable.current = action.plugged;
      setPendingEthernet(true);
    }
    send({ type: "board_input", action });
  }, []);

  const runScenario = useCallback(
    (source: string, options: { seed: string; limitTicks?: number }) => {
      if (!loaded || !resetAvailable || loadInProgressRef.current || scenarioBusy()) return;
      dispatchScenario({ type: "run" });
      send({ type: "scenario_run", source, ...options });
    },
    [loaded, resetAvailable],
  );

  const stopScenario = useCallback(() => {
    if (!scenarioBusy()) return;
    const wasLoading = scenarioStateRef.current.status === "loading-module";
    send({ type: "scenario_stop" });
    clearScenarioStopTimer();
    if (wasLoading) {
      dispatchScenario({ type: "stop_loading" });
      return;
    }
    scenarioStopTimerRef.current = setTimeout(() => {
      if (scenarioStateRef.current.status === "running") forceStopScenario();
    }, 2000);
  }, [forceStopScenario]);

  const compileScenario = useCallback((source: string) => {
    send({
      type: "scenario_compile",
      source,
      requestId: ++compileRequestRef.current,
    });
  }, []);
  const requestScenarioTypes = useCallback(() => send({ type: "scenario_types" }), []);

  const uiState = deriveEmulatorUiState({
    loaded,
    loading,
    loadError,
    running,
    scenarioRunning: scenarioState.status === "running",
    scenarioLoading: scenarioState.status === "loading-module",
    halted,
    tick,
  });

  return {
    inputCaps: recordingBoard === board ? inputCaps : undefined,
    recording: recordingBoard === board ? recording : initialRecording(),
    sendBoardInput,
    capture, clearCapture, pendingEthernet,
    pendingDrives: recordingBoard === board ? pendingDrives : new Map<number, DriveLevel>(),
    pendingAnalog: recordingBoard === board ? pendingAnalog : new Map<number, number>(),
    scenario: scenarioState,
    runScenario,
    stopScenario,
    forceStopScenario,
    compileScenario,
    requestScenarioTypes,
    uiState,
    fileName,
    loadError,
    loadErrorKind,
    sampleError,
    dismissSampleError,
    retryLoad,
    reset,
    resetAvailable,
    saveState,
    restoreState,
    bootConfig,
    bootConfigReady,
    bootSettingBusy,
    liveBoot,
    mmioWarnings,
    bootNotice,
    busDevices: boot.busDevices,
    acceptedDeviceSpecs: boot.acceptedDeviceSpecs,
    setBusDevices: (specs: string[]) => {
      if (!boot.change({ type: "set_bus_devices", specs }, undefined, bootChangeAllowed())) bootChangeRejected();
    },
    setMmioPolicy,
    setBootRom,
    setBootRomForRestore,
    clearBootRom,
    failFileRead,
    failSampleLoad,
    beginSampleLoad,
    beginFileRead,
    loadInProgress,
    wasmReady,
    loaded,
    running,
    halted,
    haltReason,
    tick,
    sysClkHz,
    speed,
    targetSpeed,
    /** WF-D: per-port UART TX output, indexed by port number. */
    uartOutputs,
    /** Reset terminal disclosure state for each load or reset. */
    uartEpoch,
    rttOutput,
    hasDefmt,
    rttAvailable,
    warning,
    ledOn,
    ledRgb,
    ledMask,
    gpio,
    error,
    dismissError,
    loadElf,
    run,
    pause,
    step,
    setTargetSpeed,
    debugSnapshotRaw,
    subscribeDebugSnapshot,
    unsubscribeDebugSnapshot,
    requestDebugSnapshot,
    pushUartRx,
    dismissWarning,
  };
}
