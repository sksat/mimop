import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import type {
  GpioSnapshot,
  LedRgb,
  SpeedTarget,
  WorkerCommand,
  WorkerEvent,
} from "../worker/protocol";
import EmulatorWorker from "../worker/emulator.worker?worker";

export function useEmulatorWorker(board: Board) {
  const [wasmReady, setWasmReady] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [running, setRunning] = useState(false);
  const [halted, setHalted] = useState(false);
  const [haltReason, setHaltReason] = useState<string | undefined>(undefined);
  const [tick, setTick] = useState(0);
  const [sysClkHz, setSysClkHz] = useState(125_000_000);
  const [speed, setSpeed] = useState<number | undefined>(undefined);
  const [targetSpeed, setTargetSpeedState] = useState<SpeedTarget>("unlimited");
  const [uartOutput, setUartOutput] = useState("");
  const [rttOutput, setRttOutput] = useState("");
  const [hasDefmt, setHasDefmt] = useState(false);
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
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

  const workerRef = useRef<InstanceType<typeof EmulatorWorker> | null>(null);

  function send(cmd: WorkerCommand) {
    workerRef.current?.postMessage(cmd);
  }

  useEffect(() => {
    const worker = new EmulatorWorker();
    workerRef.current = worker;

    worker.onmessage = (e: MessageEvent<WorkerEvent>) => {
      const event = e.data;
      switch (event.type) {
        case "ready":
          send({ type: "init", board });
          break;
        case "init_done":
          setSysClkHz(event.sysClkHz);
          setWasmReady(true);
          break;
        case "load_done":
          setLoaded(true);
          setRunning(false);
          setWarning(null);
          setError(null);
          break;
        case "warning":
          setWarning(event.message);
          break;
        case "error":
          setError(event.message);
          break;
        case "state":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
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
          setUartOutput((prev) => prev + event.data);
          break;
        case "rtt":
          setRttOutput((prev) => prev + event.data);
          if (event.format === "defmt") setHasDefmt(true);
          break;
        case "step_done":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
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
      workerRef.current = null;
      worker.terminate();
    };
  }, [board, setWarning]);

  const loadElf = useCallback((data: Uint8Array) => {
    setUartOutput("");
    setRttOutput("");
    setHasDefmt(false);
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
    send({ type: "load_elf", data });
  }, [setWarning]);

  const run = useCallback(() => {
    send({ type: "run" });
  }, []);

  const pause = useCallback(() => {
    send({ type: "pause" });
  }, []);

  const step = useCallback(() => {
    send({ type: "step" });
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
      if (bytes.length === 0) return;
      send({ type: "push_uart_rx", port, data: bytes });
    },
    [],
  );

  return {
    wasmReady,
    loaded,
    running,
    halted,
    haltReason,
    tick,
    sysClkHz,
    speed,
    targetSpeed,
    uartOutput,
    rttOutput,
    hasDefmt,
    warning,
    ledOn,
    ledRgb,
    gpio,
    error,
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
