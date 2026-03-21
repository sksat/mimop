import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import type { LedRgb, SpeedTarget, WorkerCommand, WorkerEvent } from "../worker/protocol";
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
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
  const [ledRgb, setLedRgb] = useState<LedRgb | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  const workerRef = useRef<InstanceType<typeof EmulatorWorker> | null>(null);

  function send(cmd: WorkerCommand) {
    workerRef.current?.postMessage(cmd);
  }

  useEffect(() => {
    // Reset all state when board changes to avoid stale UI
    setWasmReady(false);
    setLoaded(false);
    setRunning(false);
    setHalted(false);
    setHaltReason(undefined);
    setTick(0);
    setSpeed(undefined);
    setTargetSpeedState("unlimited");
    setUartOutput("");
    setLedOn(undefined);
    setLedRgb(undefined);
    setError(null);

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
          setError(null);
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
          break;
        case "uart":
          setUartOutput((prev) => prev + event.data);
          break;
        case "step_done":
          setTick(event.tick);
          setLedOn(event.ledOn);
          setLedRgb(event.ledRgb);
          setHalted(event.halted);
          setHaltReason(event.haltReason);
          break;
      }
    };

    return () => {
      workerRef.current = null;
      worker.terminate();
    };
  }, [board]);

  const loadElf = useCallback((data: Uint8Array) => {
    setUartOutput("");
    setError(null);
    send({ type: "load_elf", data });
  }, []);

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
    ledOn,
    ledRgb,
    error,
    loadElf,
    run,
    pause,
    step,
    setTargetSpeed,
  };
}
