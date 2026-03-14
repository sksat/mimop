import { useCallback, useEffect, useRef, useState } from "react";
import { initWasm, createEmulator, EmulatorBridge } from "./wasm";
import { ElfLoader } from "./components/ElfLoader";
import { Controls } from "./components/Controls";
import { UartTerminal } from "./components/UartTerminal";
import { LedIndicator } from "./components/LedIndicator";
import { StatusBar } from "./components/StatusBar";

const STEPS_PER_FRAME = 500_000;

export default function App() {
  const [wasmReady, setWasmReady] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [running, setRunning] = useState(false);
  const [halted, setHalted] = useState(false);
  const [haltReason, setHaltReason] = useState<string | undefined>(undefined);
  const [tick, setTick] = useState(0);
  const [sysClkHz, setSysClkHz] = useState(125_000_000);
  const [speed, setSpeed] = useState<number | undefined>(undefined);
  const [uartOutput, setUartOutput] = useState("");
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);

  const emulatorRef = useRef<EmulatorBridge | null>(null);
  const runningRef = useRef(false);
  const rafRef = useRef<number>(0);
  const lastWallTimeRef = useRef(0);
  const lastTickRef = useRef(0);

  // Initialize WASM on mount (StrictMode-safe)
  useEffect(() => {
    let cancelled = false;
    initWasm()
      .then(() => {
        if (cancelled) return;
        setWasmReady(true);
        const emu = createEmulator("pico");
        emulatorRef.current = emu;
        setSysClkHz(emu.sys_clk_hz());
      })
      .catch((e) => {
        if (!cancelled) setError(`WASM init failed: ${e}`);
      });
    return () => {
      cancelled = true;
      emulatorRef.current?.free();
      emulatorRef.current = null;
    };
  }, []);

  const updateState = useCallback(() => {
    const emu = emulatorRef.current;
    if (!emu) return;
    setTick(emu.current_tick());
    setHalted(emu.is_halted());
    setHaltReason(emu.halt_reason());
    setLedOn(emu.led_on());

    const uart = emu.drain_uart0_tx_string();
    if (uart.length > 0) {
      setUartOutput((prev) => prev + uart);
    }
  }, []);

  // Emulation loop using requestAnimationFrame
  const runLoop = useCallback(() => {
    const emu = emulatorRef.current;
    if (!emu || !runningRef.current) return;

    const executed = emu.step_batch(STEPS_PER_FRAME);
    updateState();

    // Measure emulation speed (virtual time / wall-clock time)
    const now = performance.now();
    const currentTick = emu.current_tick();
    const wallDeltaMs = now - lastWallTimeRef.current;
    if (wallDeltaMs >= 500) {
      const tickDelta = currentTick - lastTickRef.current;
      const virtualSeconds = tickDelta / sysClkHz;
      const wallSeconds = wallDeltaMs / 1000;
      setSpeed(wallSeconds > 0 ? virtualSeconds / wallSeconds : undefined);
      lastWallTimeRef.current = now;
      lastTickRef.current = currentTick;
    }

    if (executed === 0 || emu.is_halted()) {
      runningRef.current = false;
      setRunning(false);
      return;
    }

    rafRef.current = requestAnimationFrame(runLoop);
  }, [updateState, sysClkHz]);

  const handleLoad = useCallback(
    (data: Uint8Array) => {
      // Discard old emulator and create fresh one (full reset)
      const old = emulatorRef.current;
      emulatorRef.current = null;
      try { old?.free(); } catch { /* already freed or borrowed */ }

      const fresh = createEmulator("pico");
      try {
        fresh.load_elf(data);
        emulatorRef.current = fresh;
        setSysClkHz(fresh.sys_clk_hz());
        setLoaded(true);
        setRunning(false);
        runningRef.current = false;
        setUartOutput("");
        setError(null);
        updateState();
      } catch (e) {
        try { fresh.free(); } catch { /* ignore */ }
        setError(`ELF load failed: ${e}`);
      }
    },
    [updateState],
  );

  const handleRun = useCallback(() => {
    if (runningRef.current) return;
    runningRef.current = true;
    setRunning(true);
    setError(null);
    lastWallTimeRef.current = performance.now();
    lastTickRef.current = emulatorRef.current?.current_tick() ?? 0;
    rafRef.current = requestAnimationFrame(runLoop);
  }, [runLoop]);

  const handlePause = useCallback(() => {
    runningRef.current = false;
    setRunning(false);
    setSpeed(undefined);
    cancelAnimationFrame(rafRef.current);
  }, []);

  const handleStep = useCallback(() => {
    const emu = emulatorRef.current;
    if (!emu || runningRef.current) return;
    emu.step_one();
    updateState();
  }, [updateState]);

  // Cleanup animation frame on unmount
  useEffect(() => {
    return () => {
      cancelAnimationFrame(rafRef.current);
    };
  }, []);

  if (!wasmReady) {
    return <div style={{ padding: 24 }}>Loading WASM...</div>;
  }

  return (
    <div
      style={{
        maxWidth: 720,
        margin: "0 auto",
        padding: 24,
        display: "flex",
        flexDirection: "column",
        gap: 16,
      }}
    >
      <h1 style={{ margin: 0, fontSize: 24 }}>essiun</h1>
      <StatusBar
        board="Raspberry Pi Pico"
        halted={halted}
        haltReason={haltReason}
        running={running}
        error={error}
      />
      <ElfLoader onLoad={handleLoad} disabled={running} />
      <Controls
        running={running}
        loaded={loaded}
        halted={halted}
        tick={tick}
        sysClkHz={sysClkHz}
        speed={speed}
        onRun={handleRun}
        onPause={handlePause}
        onStep={handleStep}
      />
      <LedIndicator on={ledOn} />
      <UartTerminal output={uartOutput} />
    </div>
  );
}
