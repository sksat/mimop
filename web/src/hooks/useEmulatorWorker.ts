import { outline, parseBoardView } from "@sksat/mimop-component-view";
import { setNativeBoard } from "../nativeBoard";
import { BOARDS, uartPortsForBoard } from "../boards";
import { nativeToken, workbenchConnection, unconnected } from "../session/websocket";
import { elfParts, type Part } from "../memory/elf";
import { TerminalSession } from "../terminal/session";
import { useDisplay } from "./useDisplay";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import { initialRecording } from "../recording/log";
import { useBoardInputs } from "./useBoardInputs";
import { useWarning } from "./useWarning";
import type {
  UsbState,
  UsbCommand,
  GpioSnapshot,
  LedRgb,
  SpeedTarget,
  SessionCommand,
  EventPayload,
} from "../session/protocol";
import { createWorkerTransport } from "../session/worker";
import { blocked, type Action, type ConnectSnapshot, workerAccess, type Transport, type SessionStatus } from "../session/transport";
import { deriveEmulatorUiState } from "./emulatorUiState";
import { initialScenarioClientState, scenarioClientReducer, scenarioIsBusy, scenarioMessageAccepted, type ScenarioClientAction } from "./scenarioClient";
import { firmwareLoadError, type MmioPolicy } from "../boot/bootConfig";
import { useBootChannel } from "./useBootChannel";
import { RequiredBootRomError } from "../boot/requiredRom";
import type { BootSession } from "./useBootSettings";

const createTransport = () => nativeToken ? workbenchConnection(nativeToken) : createWorkerTransport();
export function useEmulatorWorker(board: Board, bootSession?: BootSession, deferInit = false, factory: () => Transport = createTransport) {
  const [status, setStatus] = useState<SessionStatus>(nativeToken ? unconnected : workerAccess);
  const bootSessionRef = useRef(bootSession);
  useEffect(() => { bootSessionRef.current = bootSession; }, [bootSession]);
  const [transportRevision, setTransportRevision] = useState(0);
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
  /** The USB drive that the board shows in BOOTSEL mode. */
  const [bootDrive, setBootDrive] = useState<string | null>(null);
  const [heldPins, setHeldPins] = useState<readonly string[]>([]);
  const copyRef = useRef<{ data: Uint8Array; name: string; resolve: (program: boolean) => void } | null>(null);
  const failCopy = useCallback(() => {
    copyRef.current?.resolve(false);
    copyRef.current = null;
  }, []);
  const [tick, setTick] = useState(0);
  const [sysClkHz, setSysClkHz] = useState(125_000_000);
  const [speed, setSpeed] = useState<number | undefined>(undefined);
  const [targetSpeed, setTargetSpeedState] = useState<SpeedTarget>(bootSession?.speed ?? 1);
  const selectedSpeed = useRef(targetSpeed);
  const [usb, setUsb] = useState<UsbState>();
  const reconnectUsb = useRef(false);
  const [loadId, setLoadId] = useState(0);
  const [terminals] = useState(() => new TerminalSession());
  const [rttAvailable, setRttAvailable] = useState<boolean | null>(null);
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
  const [ledMask, setLedMask] = useState<number>();
  const [linkMbps, setLinkMbps] = useState(0);
  const [ledRgb, setLedRgb] = useState<LedRgb | undefined>(undefined);
  /**
   * UI-6: latest GPIO output snapshot, updated on every `state` /
   * `step_done` event. Feeds `BoardRenderer` so pin labels overlay
   * live output-high / output-enable state.
   */
  const [gpio, setGpio] = useState<GpioSnapshot | undefined>(undefined);
  const { warning, setWarning, dismissWarning } = useWarning();
  const [error, setError] = useState<string | null>(null);

  /**
   * UI-5: latest integrated debug snapshot envelope (raw JSON string).
   * Kept unparsed here so the hook stays cheap; the DebugDrawer lazily
   * parses it when the user has the panel open.
   */
  /** Where the loaded ELF file puts what; null while no such file is known. */
  const [memoryParts, setMemoryParts] = useState<Part[] | null>(null);
  const [debugSnapshotRaw, setDebugSnapshotRaw] = useState<string | null>(
    null,
  );

  // Advance before sending a load so queued events cannot undo the clear.
  // Identity separates transports that reuse the same generation numbers.
  const generationRef = useRef(0);
  const transportRef = useRef<Transport | null>(null);

  const { canvas, showFrame, joinDisplay } = useDisplay();
  const [remoteProject, setRemoteProject] = useState<ConnectSnapshot["project"]>();
  const [joinedBoard, setJoinedBoard] = useState<Board>();
  const activeBoard = joinedBoard ?? board;
  const boardRequest = useRef<{ board: Board; resolve: () => void; reject: (error: Error) => void } | null>(null);
  const project = useRef<{peer?:import("../session/protocol").UsbPeer;data:Uint8Array;name:string;resolve:()=>void;reject:(error:Error)=>void} | null>(null);
  const allowed = useCallback((action: Action) => {
    const transport = transportRef.current;
    return !!transport && !blocked(transport.status, action);
  }, []);
  const send = useCallback((cmd: SessionCommand) => {
    const transport = transportRef.current;
    if (transport?.status.connection.state === "open") transport.send(cmd);
  }, []);
  const requestBoard = useCallback((next: Board) => new Promise<void>((resolve, reject) => {
    if (!allowed("firmware") || boardRequest.current) return reject(new Error("Emulator unavailable."));
    boardRequest.current = { board: next, resolve, reject };
    send({ type: "init", board: next });
  }), [allowed, send]);

  const { setInputCaps, setRecordingBoard, dispatchRecording, clearPendingDrives, clearCapture, acceptInput, controls } = useBoardInputs(activeBoard, send, allowed);
  const resetSessionOutput = useCallback(() => {
    clearCapture();
    terminals.reset(generationRef.current);
  }, [clearCapture, terminals]);

  const boot = useBootChannel(send, bootSessionRef);
  const { bootConfig, bootConfigReady, bootSettingBusy, liveBoot, mmioWarnings, bootNotice, clearReady, clearWarnings } = boot;
  // The worker message handler outlives renders, so it reads the config through a ref.
  const bootRomConfiguredRef = useRef(false);
  useEffect(() => { bootRomConfiguredRef.current = bootConfig.bootRom !== null; }, [bootConfig.bootRom]);

  const forceStopScenario = useCallback((fatalEvent?: Extract<EventPayload, { type: "scenario_fatal" }>) => {
    clearScenarioStopTimer();
    const retired = transportRef.current;
    transportRef.current = null;
    retired?.close();
    recoveringRef.current = true;
    dispatchScenario(fatalEvent
      ? { type: "message", event: fatalEvent, epoch: generationRef.current, compileRequestId: compileRequestRef.current }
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
    generationRef.current = 0;
    resetSessionOutput();
    setTransportRevision((n) => n + 1);
  }, [clearReady, setInputCaps, dispatchRecording, clearPendingDrives, resetSessionOutput]);

  useEffect(() => {
    clearScenarioStopTimer();
    lastGoodLoadRef.current = null;
    loadKindRef.current = null;
    recoveringRef.current = false;
  }, [board]);

  const beginReload = useCallback(() => {
    failCopy();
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
    generationRef.current += 1;
    resetSessionOutput();
    setRttAvailable(null);
    setDebugSnapshotRaw(null);
    setMemoryParts(null);
    setGpio(undefined);
    clearWarnings();
    setWarning(null);
    setError(null);
  }, [failCopy, setLoadBusy, resetSessionOutput, setWarning, clearWarnings]);

  useEffect(() => {
    if (deferInit) return;
    const transport = factory();
    let uartPorts = uartPortsForBoard(board);
    const pendingSaves = pendingSavesRef.current;
    transportRef.current = transport;
    // The transport starts here, so its first status is known only now.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setStatus(transport.status);
    setJoinedBoard(undefined);
    setUsb(undefined);
    let snapshot: { sessionId: string; sequence: number } | undefined;
    generationRef.current = 0;
    terminals.reset(0);

    function applyState(event: Omit<Extract<EventPayload, { type: "state" }>, "type">) {
      setTick(event.tick);
      setLedOn(event.ledOn);
      setLedRgb(event.ledRgb);
      setLedMask(event.ledMask);
      if (event.linkMbps !== undefined) setLinkMbps(event.linkMbps);
      setHalted(event.halted);
      setHaltReason(event.haltReason);
      setBootDrive(event.bootDrive ?? null);
      setHeldPins(event.heldPins ?? []);
      setRunning(event.running);
      if (event.speed !== undefined) {
        setSpeed(event.speed);
      }
      if (!event.running) {
        setSpeed(undefined);
      }
      setTargetSpeedState(event.targetSpeed);
      if (event.gpio !== undefined) setGpio(event.gpio);
    }

    const unsubscribe = transport.subscribe(event => {
      if (transportRef.current !== transport || transport.status.connection.state === "closed") return;
      // Recovery sends the next load before initial boot acknowledgments arrive.
      const replayAck = event.type === "boot_config" && boot.expectsReplayAck();
      // Editor replies belong to the board and compile request, across resets.
      const editor = event.type === "scenario_types" || event.type === "scenario_compiled";
      // The generations of another session start again.
      const joins = event.type === "connect_snapshot" && event.sessionId !== snapshot?.sessionId;
      if (event.epoch < generationRef.current && !replayAck && !editor && !joins) return;
      switch (event.type) {
        case "frame":
          if (event.epoch === generationRef.current) showFrame(event);
          break;
        case "connect_snapshot": {
          if (snapshot?.sessionId === event.sessionId && event.sequence <= snapshot.sequence) return;
          const previousEpoch = generationRef.current;
          const replaced = joins && !!snapshot;
          snapshot = { sessionId: event.sessionId, sequence: event.sequence };
          generationRef.current = event.epoch;
          if (boardRequest.current?.board === event.board && event.epoch > previousEpoch) {
            boardRequest.current.resolve();
            boardRequest.current = null;
          }
          if (replaced) rejectPending("Session replaced.");
          const inventory = BOARDS.some(b=>b.id===event.board) ? undefined : event.inventory;
          const buttons = [...(event.inputs?.buttons ?? []), ...(event.inputs?.reset ? ["RESET"] : [])];
          const view = inventory && (event.view ? parseBoardView(event.view) :
            outline(event.board, inventory.pins, inventory.leds, buttons));
          setNativeBoard(event.board, inventory, view, event.registered, requestBoard);
          uartPorts = uartPortsForBoard(event.board);
          setJoinedBoard(event.board);
          setUsb(event.usb);
          if (reconnectUsb.current && !joins && event.epoch > previousEpoch && event.usb && !event.usb.cable) {
            transport.send({ type: "usb_cable", plugged: true });
          }
          reconnectUsb.current = false;
          setRemoteProject(event.project);
          setRecordingBoard(event.board);
          setInputCaps(event.inputs);
          clearPendingDrives();
          const fresh = event.loaded && event.tick === 0 && transport.status.capabilities.firmware && transport.status.role === "control" && !joins && event.epoch > previousEpoch;
          dispatchRecording({ ...initialRecording(), driven: event.driven, analog: event.analog, ethernet: event.ethernet,
            status: fresh ? "recording" : "joined" });
          resetSessionOutput();
          event.terminals.uart.forEach((tail, port) => terminals.uart[port]?.restore(tail));
          if (event.terminals.usb) terminals.usb.restore(event.terminals.usb);
          terminals.rtt.restore(event.terminals.rtt);
          terminals.defmt.restore(event.terminals.defmt);
          joinDisplay(event.frame);
          boot.join(event);
          dispatchScenario({ type: "init" });
          lastLoadRef.current = lastGoodLoadRef.current = pendingRestoreFirmwareRef.current = null;
          recoveringRef.current = loadingRef.current = false;
          loadKindRef.current = null;
          firmwareLoadedRef.current = event.loaded;
          setLoaded(event.loaded);
          setFileName(event.firmware ?? (event.loaded ? `snapshot (tick ${event.tick})` : null));
          setLoading(false);
          setLoadBusy(false);
          setLoadError(null);
          setLoadErrorKind(null);
          setSampleError(null);
          setWarning(null);
          setError(null);
          if (joins || event.epoch !== previousEpoch) setLoadId(id => id + 1);
          setMemoryParts(null);
          setDebugSnapshotRaw(null);
          setResetAvailable(event.resetAvailable);
          setSysClkHz(event.sysClkHz);
          setRttAvailable(event.rtt);
          setWasmReady(true);
          selectedSpeed.current = event.targetSpeed;
          setGpio(event.gpio);
          setLinkMbps(event.linkMbps ?? 0);
          setSpeed(event.speed);
          applyState(event);
          break;
        }
        case "project_prepared":
          if (project.current) send({type:"load_project",peer:project.current.peer,data:project.current.data,name:project.current.name});
          break;
        case "project_failed":
          project.current?.reject(new Error(event.message));
          project.current = null;
          break;
        case "project_loaded":
          // load_done precedes the new wiring. Publish the project only with its boot_config.
          clearReady();
          boot.restoreAcknowledged();
          project.current?.resolve();
          project.current = null;
          break;
        case "ready":
          setLinkMbps(0);
          clearCapture();
          clearPendingDrives();
          setRecordingBoard(board);
          setDebugSnapshotRaw(null);
          setMemoryParts(null);
          setInputCaps(undefined);
          dispatchRecording(initialRecording());
          send({ type: "init", board });
          break;
        case "init_done":
          send({ type: "set_speed", target: selectedSpeed.current });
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
              generationRef.current = 1;
              terminals.reset(1);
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
          if (boot.acceptConfig(event, firmwareLoadedRef.current && !!lastGoodLoadRef.current)) beginReload();
          break;
        }
        case "bus_components":
          boot.acceptBusComponents(event);
          break;
        case "mmio_warnings":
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
          setMemoryParts(lastGoodLoadRef.current && elfParts(lastGoodLoadRef.current.data));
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
        case "uf2_copied": {
          const copy = copyRef.current;
          copyRef.current = null;
          if (event.firmware !== null) {
            // Another client may have sent the file; only its name is known here.
            lastLoadRef.current = lastGoodLoadRef.current = copy && { data: copy.data, name: copy.name };
            setFileName(event.firmware);
            setMemoryParts(copy ? elfParts(copy.data) : null);
            setRttAvailable(event.rtt);
            setResetAvailable(true);
          } else setWarning("The UF2 file is in flash. It has no program that the chip can start.");
          copy?.resolve(event.firmware !== null);
          break;
        }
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
          generationRef.current = event.epoch;
          resetSessionOutput();
          setRttAvailable(event.rtt);
          setLoaded(true);
          loadingRef.current = false;
          setLoading(false);
          setLoadBusy(false);
          setLoadError(null);
          setLoadErrorKind(null);
          setSampleError(null);
          setResetAvailable(event.firmware !== null);
          setLoadId(id => id + 1);
          setFileName(event.firmware ?? `snapshot (tick ${event.tick})`);
          setRunning(false);
          setTick(event.tick);
          setError(null);
          setDebugSnapshotRaw(null);
          setMemoryParts(lastGoodLoadRef.current && elfParts(lastGoodLoadRef.current.data));
          dispatchScenario({ type: "load" });
          pendingRestoreRef.current?.resolve({ firmware: event.firmware, tick: event.tick });
          pendingRestoreRef.current = null;
          break;
        case "scenario_started":
          if (!dispatchScenario({ type: "message", event, epoch: generationRef.current, compileRequestId: compileRequestRef.current })) break;
          generationRef.current = event.epoch;
          resetSessionOutput();
          setTick(0);
          break;
        case "scenario_progress":
          if (!scenarioMessageAccepted(event, generationRef.current)) break;
          setTick(event.tick);
          break;
        case "scenario_done":
          if (!dispatchScenario({ type: "message", event, epoch: generationRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          setTick(event.tick);
          break;
        case "scenario_stopped":
          if (!dispatchScenario({ type: "message", event, epoch: generationRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          if (event.epoch > generationRef.current) {
            generationRef.current = event.epoch;
            resetSessionOutput();
          }
          setTick(event.tick);
          break;
        case "scenario_compile_error":
        case "scenario_compiled":
        case "scenario_types":
          dispatchScenario({ type: "message", event, epoch: generationRef.current, compileRequestId: compileRequestRef.current });
          break;
        case "scenario_error":
          if (!dispatchScenario({ type: "message", event, epoch: generationRef.current, compileRequestId: compileRequestRef.current })) break;
          clearScenarioStopTimer();
          if (event.epoch > generationRef.current) {
            generationRef.current = event.epoch;
            resetSessionOutput();
          }
          break;
        case "scenario_fatal":
          forceStopScenario(event);
          break;
        case "warning":
          if (typeof event.epoch !== "number") break;
          if (event.message.startsWith("board_input:")) clearPendingDrives();
          setWarning(event.message);
          break;
        case "ethernet_frames":
        case "recording":
        case "input_applied":
        case "host_drives":
          acceptInput(event);
          break;
        case "error":
          reconnectUsb.current = false;
          boardRequest.current?.reject(new Error(event.message));
          boardRequest.current = null;
          failCopy();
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
        case "usb_tx":
          terminals.usb.append(event.data);
          break;
        case "usb_state":
          setUsb(event.usb);
          break;
        case "state":
          if (event.usb) setUsb(event.usb);
          applyState(event);
          break;
        case "uart":
          if (typeof event.epoch !== "number") break;
          if (uartPorts.includes(event.port) && terminals.uart[event.port]) terminals.uart[event.port].append(event.data);
          else console.warn(`useEmulatorWorker: dropped ${event.data.length} B of UART output for unhandled port ${event.port}`);
          break;
        case "rtt":
          // Same WF-G guard as `uart`: a load or reset clears the RTT
          // pane, so output drained before it must not reappear.
          if (typeof event.epoch !== "number") break;
          terminals[event.format === "defmt" ? "defmt" : "rtt"].append(event.data);
          break;
        case "step_done":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
          setLedMask(event.ledMask);
          if (event.linkMbps !== undefined) setLinkMbps(event.linkMbps);
          setHalted(event.halted);
          setHaltReason(event.haltReason);
          setBootDrive(event.bootDrive ?? null);
          setHeldPins(event.heldPins ?? []);
          if (event.gpio !== undefined) setGpio(event.gpio);
          break;
        case "debug_snapshot":
          // UI-5: keep the raw envelope string; DebugDrawer parses it.
          setDebugSnapshotRaw(event.data);
          break;
      }
    }, next => {
      if (transportRef.current !== transport) return;
      setStatus(next);
      if (next.connection.state === "connecting") {
        rejectPending("Session disconnected.");
        setLoadBusy(false);
        setLoading(false);
        loadingRef.current = false;
      }
      if (next.connection.state === "closed") {
        rejectPending(next.connection.reason);
        setError(next.connection.reason);
        setRunning(false);
      }
    });

    function rejectPending(reason: string) {
      const error = new Error(reason);
      for (const request of pendingSaves.values()) request.reject(error);
      pendingSaves.clear();
      project.current?.reject(error);
      project.current = null;
      boardRequest.current?.reject(error);
      boardRequest.current = null;
      failCopy();
      pendingRestoreRef.current?.reject(error);
      pendingRestoreRef.current = null;
      clearScenarioStopTimer();
    }
    return () => {
      transportRef.current = null;
      unsubscribe();
      rejectPending("Emulator worker stopped.");
      transport.close();
    };
  // The worker is intentionally recreated only for a board switch or forced recovery.
  // Boot callbacks use refs and state setters, so later renders do not require a new worker.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [board, factory, deferInit, transportRevision, setWarning, terminals, setLoadBusy, resetSessionOutput, forceStopScenario, clearCapture, requestBoard]);

  const stopToLoad = useCallback(() => {
    if (!running) return;
    send({ type: "pause" });
    setRunning(false);
  }, [running, send]);

  const beginFileRead = useCallback(() => {
    if (!allowed("firmware") || loadInProgressRef.current || scenarioBusy()) return false;
    stopToLoad();
    setLoadBusy(true);
    return true;
  }, [allowed, stopToLoad, setLoadBusy]);

  const loadElf = useCallback((data: Uint8Array, name = "firmware", staged = false) => {
    if (!allowed("firmware") || loadingRef.current || scenarioBusy()) return;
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
    setBootDrive(null);
    failCopy();
    setTick(0);
    // WF-G: close the previous UART generation before clearing, so any
    // event still in flight from it is recognisably stale on arrival.
    if (!nativeToken) generationRef.current += 1;
    setUsb(undefined);
    setLoadId(id => id + 1);
    resetSessionOutput();
    setRttAvailable(null);
    setWarning(null);
    setError(null);
    // UI-5 follow-up: discard the previous firmware's snapshot immediately
    // so the DebugDrawer never renders a stale envelope while the new ELF
    // is loading. A fresh envelope arrives right after `load_done` when a
    // subscription is active (see the worker's load_elf handler).
    setMemoryParts(null);
    setDebugSnapshotRaw(null);
    // UI-6: drop the previous firmware's GPIO snapshot immediately so the
    // BoardRenderer never paints stale pin state during the load window.
    // A fresh snapshot arrives with the initial `state` event that the
    // worker posts right after `load_done`.
    setGpio(undefined);
    if (!staged) send({ type: "load_elf", data, name });
  }, [allowed, failCopy, setLoadBusy, resetSessionOutput, setWarning, send]);

  /** Resolves to whether the file has a program and is the firmware of the board now. */
  const copyUf2 = useCallback((data: Uint8Array, name: string) => new Promise<boolean>(resolve => {
    if (!allowed("firmware") || loadInProgressRef.current || scenarioBusy() || copyRef.current) return resolve(false);
    setError(null);
    copyRef.current = { data, name, resolve };
    send({ type: "copy_uf2", data, name });
  }), [allowed, send]);

  const loadProject = useCallback((data:Uint8Array,name:string,specs:string[],peer?:import("../session/protocol").UsbPeer,fixedSysClock=false) =>
    new Promise<void>((resolve,reject) => {
      if (!allowed("firmware") || !allowed("wiring") || project.current) return reject(new Error("Emulator unavailable."));
      project.current = {peer,data,name,reject,resolve:()=>{ loadElf(data,name,true); resolve(); }};
      send({type:"prepare_project",specs,...(fixedSysClock && {fixedSysClock})});
    }),[allowed, loadElf, send]);

  /** Starts over on a board, in a session that outlives its boards. */
  const reset = useCallback(() => {
    if (!allowed("run") || !loaded || !resetAvailable || loadInProgressRef.current || scenarioBusy()) return;
    if (!nativeToken) beginReload();
    else reconnectUsb.current = !!usb?.cable;
    send({ type: "reset" });
  }, [allowed, loaded, resetAvailable, beginReload, send, usb?.cable]);

  const saveState = useCallback((compressed: boolean) => new Promise<{ bytes: Uint8Array; tick: number }>((resolve, reject) => {
    if (!allowed("saveState") || !loaded || running || loadInProgressRef.current || scenarioBusy()) { reject(new Error("Pause a loaded emulator before saving a snapshot.")); return; }
    const requestId = ++saveRequestRef.current;
    pendingSavesRef.current.set(requestId, { resolve, reject });
    send({ type: "save_state", requestId, compressed });
  }), [allowed, loaded, running, send]);

  const restoreState = useCallback((data: Uint8Array, firmware?: { name: string; bytes: Uint8Array }) => new Promise<{ firmware: string | null; tick: number }>((resolve, reject) => {
    if (pendingRestoreRef.current) { reject(new Error("A snapshot restore is already in progress.")); return; }
    if (!allowed("saveState") || loadInProgressRef.current || scenarioBusy()) { reject(new Error("The emulator is busy. Try again when it is idle.")); return; }
    stopToLoad();
    pendingRestoreRef.current = { resolve, reject };
    pendingRestoreFirmwareRef.current = firmware ? { data: firmware.bytes, name: firmware.name } : lastGoodLoadRef.current;
    send({ type: "restore_state", data, firmware });
  }), [allowed, stopToLoad, send]);

  const bootChangeAllowed = (forRestore = false, action: Action = "boot") => allowed(action) && !running && !scenarioBusy() && !loadInProgressRef.current && (!loaded || resetAvailable || forRestore);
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
    if (!allowed("firmware") || loadInProgressRef.current || scenarioBusy()) return false;
    stopToLoad();
    setLoadBusy(true);
    samplePreviousRef.current = { loaded, fileName };
    setSampleError(null);
    setFileName(name);
    setLoading(true);
    setLoadError(null);
    setLoadErrorKind(null);
    setLoaded(false);
    return true;
  }, [allowed, stopToLoad, setLoadBusy, loaded, fileName]);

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
    setLoadError(firmwareLoadError(name, reason, bootRomConfiguredRef.current));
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
    if (allowed("run") && !scenarioBusy()) send({ type: "run" });
  }, [allowed, send]);

  const pause = useCallback(() => {
    if (allowed("run") && !scenarioBusy()) send({ type: "pause" });
  }, [allowed, send]);

  const step = useCallback(() => {
    if (allowed("run") && !scenarioBusy()) send({ type: "step" });
  }, [allowed, send]);

  const setTargetSpeed = useCallback((target: SpeedTarget) => {
    if (!allowed("speed")) return;
    selectedSpeed.current = target;
    bootSessionRef.current?.setSpeed(target);
    setTargetSpeedState(target);
    send({ type: "set_speed", target });
  }, [allowed, send]);

  const subscribeDebugSnapshot = useCallback((intervalMs?: number) => {
    send({ type: "subscribe_debug_snapshot", intervalMs });
  }, [send]);

  const unsubscribeDebugSnapshot = useCallback(() => {
    send({ type: "unsubscribe_debug_snapshot" });
  }, [send]);

  const requestDebugSnapshot = useCallback(() => {
    send({ type: "request_debug_snapshot" });
  }, [send]);

  const sendUsb = useCallback((command: UsbCommand) => {
    if (!allowed("input") || scenarioBusy()) return;
    send(command);
  }, [allowed, send]);

  const pushUartRx = useCallback(
    (port: number, data: Uint8Array | string) => {
      const bytes =
        typeof data === "string" ? new TextEncoder().encode(data) : data;
      if (!allowed("input") || bytes.length === 0 || scenarioBusy()) return;
      send({ type: "push_uart_rx", port, data: bytes });
    },
    [allowed, send],
  );

  const runScenario = useCallback(
    (source: string, options: { seed: string; limitTicks?: number }) => {
      if (!allowed("scenarios") || !loaded || !resetAvailable || loadInProgressRef.current || scenarioBusy()) return;
      dispatchScenario({ type: "run" });
      send({ type: "scenario_run", source, ...options });
    },
    [allowed, loaded, resetAvailable, send],
  );

  const stopScenario = useCallback(() => {
    if (!allowed("scenarios") || !scenarioBusy()) return;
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
  }, [allowed, forceStopScenario, send]);

  const compileScenario = useCallback((source: string) => {
    if (!allowed("scenarios")) return;
    send({
      type: "scenario_compile",
      source,
      requestId: ++compileRequestRef.current,
    });
  }, [allowed, send]);
  const requestScenarioTypes = useCallback(() => { if (allowed("scenarios")) send({ type: "scenario_types" }); }, [allowed, send]);

  const uiState = deriveEmulatorUiState({
    loaded,
    loading: loading || !!status.busy,
    loadError,
    running,
    scenarioRunning: scenarioState.status === "running",
    scenarioLoading: scenarioState.status === "loading-module",
    halted,
    tick,
  });

  return {
    ...status,
    requestBoard,
    takeControl: () => transportRef.current?.takeControl?.(),
    restrictions: {
      run: blocked(status, "run"), input: blocked(status, "input"),
      boot: blocked(status, "boot"), wiring: blocked(status, "wiring"),
      speed: blocked(status, "speed"), firmware: blocked(status, "firmware"),
      saveState: blocked(status, "saveState"), scenarios: blocked(status, "scenarios"),
    },
    board: activeBoard,
    remoteProject,
    ...controls,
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
    busComponents: boot.busComponents,
    acceptedComponentSpecs: boot.acceptedComponentSpecs,
    setComponents: (specs: string[], image?: Uint8Array) => {
      if (!boot.change({ type: "set_components", specs, ...(image && { image }) }, undefined, bootChangeAllowed(false, "wiring"))) bootChangeRejected();
    },
    setMmioPolicy,
    setBootRom,
    setBootRomForRestore,
    clearBootRom,
    failFileRead,
    canvas, loadProject, failSampleLoad,
    beginSampleLoad,
    beginFileRead,
    finishFileRead: () => setLoadBusy(false),
    loadInProgress: loadInProgress || !!status.busy,
    wasmReady,
    loaded,
    running,
    halted,
    haltReason,
    bootDrive, heldPins, copyUf2,
    tick,
    sysClkHz,
    speed,
    targetSpeed,
    terminals, loadId, usb, sendUsb,
    rttAvailable,
    warning,
    ledOn,
    ledRgb,
    ledMask,
    linkMbps,
    gpio,
    error,
    dismissError,
    loadElf,
    run,
    pause,
    step,
    setTargetSpeed,
    debugSnapshotRaw,
    memoryParts,
    subscribeDebugSnapshot,
    unsubscribeDebugSnapshot,
    requestDebugSnapshot,
    pushUartRx,
    dismissWarning,
  };
}
