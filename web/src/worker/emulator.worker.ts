import type { WorkerCommand, WorkerEvent, SpeedTarget } from "./protocol";
import { computeNextBatch } from "./speed-control";
import type { Scheduler } from "./scheduler";
import { createMessageChannelScheduler } from "./scheduler";

/** Minimal interface for the EmulatorBridge (for testability). */
export interface EmulatorBridgeLike {
  load_elf(data: Uint8Array): void;
  step_one(): boolean;
  step_batch(n: number): number;
  run_slice(max_ticks: number): number;
  is_halted(): boolean;
  halt_reason(): string | undefined;
  current_tick(): number;
  drain_uart0_tx_string(): string;
  poll_rtt(): void;
  drain_rtt_string(): string;
  has_rtt(): boolean;
  has_defmt(): boolean;
  is_rp2040(): boolean;
  led_on(): boolean | undefined;
  led_red_on(): boolean | undefined;
  led_green_on(): boolean | undefined;
  led_blue_on(): boolean | undefined;
  sys_clk_hz(): number;
  free(): void;
}

type CreateEmulator = (board: string) => EmulatorBridgeLike;

const DEFAULT_BATCH_SIZE = 500_000;
const STATE_INTERVAL_MS = 50; // ~20Hz state updates

/**
 * Create a message handler for the emulator worker.
 * Exported for testability — the actual worker entry point calls this
 * with `self.postMessage` and the real WASM constructor.
 */
export function createHandler(
  post: (event: WorkerEvent) => void,
  createEmulator: CreateEmulator,
) {
  let emu: EmulatorBridgeLike | null = null;
  let running = false;
  let timerId: ReturnType<typeof setTimeout> | null = null;
  let targetSpeed: SpeedTarget = "unlimited";
  let batchSize = DEFAULT_BATCH_SIZE;
  // Zero-delay scheduler for unlimited mode (bypasses setTimeout ~4ms clamp)
  const zeroDelayScheduler: Scheduler = createMessageChannelScheduler();

  // Speed measurement state
  let lastSpeedWallTime = 0;
  let lastSpeedTick = 0;
  // State update throttle (independent from speed measurement)
  let lastStateWallTime = 0;
  // Track tick from previous iteration for delta calculation
  let lastIterationTick = 0;
  // Cached sysClkHz — immutable after init, no need to cross boundary repeatedly
  let cachedSysClkHz = 125_000_000;

  function readLedRgb() {
    const r = emu!.led_red_on();
    if (r === undefined) return undefined;
    return { r, g: emu!.led_green_on()!, b: emu!.led_blue_on()! };
  }

  function readState() {
    return {
      tick: emu!.current_tick(),
      ledOn: emu!.led_on(),
      ledRgb: readLedRgb(),
      halted: emu!.is_halted(),
      haltReason: emu!.halt_reason(),
    };
  }

  function drainUart() {
    const uart = emu!.drain_uart0_tx_string();
    if (uart.length > 0) {
      post({ type: "uart", data: uart });
    }
  }

  function drainRtt() {
    if (!emu!.has_rtt()) return;
    const rtt = emu!.drain_rtt_string();
    if (rtt.length > 0) {
      post({
        type: "rtt",
        data: rtt,
        format: emu!.has_defmt() ? "defmt" : "raw",
      });
    }
  }

  function runIteration() {
    if (!emu || !running) return;

    const wallBefore = performance.now();
    const tickAfter = emu.run_slice(batchSize);
    const sliceHalted = emu.is_halted();
    const sliceLedOn = emu.led_on();
    const sliceLedRgb = readLedRgb();

    const wallAfter = performance.now();
    const wallElapsed = wallAfter - wallBefore;
    const ticksExecuted = tickAfter - lastIterationTick;
    lastIterationTick = tickAfter;

    // Measure actual speed every ~500ms
    let speed: number | undefined;
    const wallSinceLastMeasure = wallAfter - lastSpeedWallTime;
    if (wallSinceLastMeasure >= 500) {
      const tickDelta = tickAfter - lastSpeedTick;
      const virtualSec = tickDelta / cachedSysClkHz;
      const wallSec = wallSinceLastMeasure / 1000;
      speed = wallSec > 0 ? virtualSec / wallSec : undefined;
      lastSpeedWallTime = wallAfter;
      lastSpeedTick = tickAfter;
    }

    // Stop if no progress (e.g. no firmware loaded, or stuck)
    if (ticksExecuted <= 0 && !sliceHalted) {
      running = false;
      drainUart();
      drainRtt();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        halted: false,
        haltReason: undefined,
        running: false,
        speed,
        targetSpeed,
      });
      return;
    }

    // Stop on halt
    if (sliceHalted) {
      running = false;
      drainUart();
      drainRtt();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        halted: true,
        haltReason: emu.halt_reason(),
        running: false,
        speed,
        targetSpeed,
      });
      return;
    }

    // Post state + drain UART at ~20Hz (every 50ms), or immediately on speed update
    const wallSinceLastState = wallAfter - lastStateWallTime;
    if (wallSinceLastState >= STATE_INTERVAL_MS || speed !== undefined) {
      drainUart();
      drainRtt();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        halted: false,
        haltReason: undefined,
        running: true,
        speed,
        targetSpeed,
      });
      lastStateWallTime = wallAfter;
    }

    // Schedule next iteration with pacing
    const next = computeNextBatch({
      wallElapsedMs: wallElapsed,
      ticksExecuted,
      sysClkHz: cachedSysClkHz,
      targetSpeed,
      currentBatchSize: batchSize,
    });
    batchSize = next.batchSize;
    // Use MessageChannel for unlimited mode zero-delay scheduling
    // to bypass the browser's ~4ms setTimeout(0) clamp.
    if (next.sleepMs === 0 && targetSpeed === "unlimited") {
      zeroDelayScheduler.schedule(runIteration);
    } else {
      timerId = setTimeout(runIteration, next.sleepMs);
    }
  }

  return function handle(cmd: WorkerCommand) {
    switch (cmd.type) {
      case "init": {
        try {
          emu = createEmulator(cmd.board);
          cachedSysClkHz = emu.sys_clk_hz();
          post({ type: "init_done", sysClkHz: cachedSysClkHz });
        } catch (e) {
          post({ type: "error", message: String(e) });
        }
        break;
      }

      case "load_elf": {
        if (!emu) {
          post({ type: "error", message: "emulator not initialized" });
          break;
        }
        // Stop run loop before loading (pause equivalent).
        running = false;
        if (timerId !== null) {
          clearTimeout(timerId);
          timerId = null;
        }
        zeroDelayScheduler.cancel();
        // Discard remaining output from previous firmware (don't post —
        // the frontend has already cleared its terminals in loadElf()).
        emu.drain_uart0_tx_string();
        emu.drain_rtt_string();
        try {
          emu.load_elf(cmd.data);
          post({ type: "load_done" });
          // Warn if RTT not detected for RP2040 firmware.
          // Posted after load_done so the hook clears stale warnings first.
          if (emu.is_rp2040() && !emu.has_rtt()) {
            post({
              type: "warning",
              message:
                "No _SEGGER_RTT symbol or defmt metadata found — RTT/defmt output disabled",
            });
          }
          // Send initial state so UI can show tick=0, LED=OFF etc.
          post({
            type: "state",
            ...readState(),
            running: false,
            speed: undefined,
            targetSpeed,
          });
        } catch (e) {
          post({ type: "error", message: String(e) });
        }
        break;
      }

      case "run": {
        if (!emu || running) break;
        running = true;
        batchSize = DEFAULT_BATCH_SIZE;
        const now = performance.now();
        lastSpeedWallTime = now;
        lastStateWallTime = now;
        lastSpeedTick = emu.current_tick();
        lastIterationTick = lastSpeedTick;
        runIteration();
        break;
      }

      case "pause": {
        running = false;
        if (timerId !== null) {
          clearTimeout(timerId);
          timerId = null;
        }
        zeroDelayScheduler.cancel();
        if (emu) {
          drainUart();
          drainRtt();
          post({
            type: "state",
            ...readState(),
            running: false,
            speed: undefined,
            targetSpeed,
          });
        }
        break;
      }

      case "step": {
        if (!emu) {
          post({ type: "error", message: "emulator not initialized" });
          break;
        }
        emu.step_one();
        emu.poll_rtt();
        drainUart();
        drainRtt();
        post({ type: "step_done", ...readState() });
        break;
      }

      case "set_speed": {
        targetSpeed = cmd.target;
        break;
      }
    }
  };
}

// --- Worker entry point ---
// Only runs in a real Worker context (not during tests).
if (typeof (globalThis as Record<string, unknown>).WorkerGlobalScope !== "undefined") {
  (async () => {
    const { default: init, EmulatorBridge } = await import("essiun-wasm");
    const wasmUrl = (await import("essiun-wasm/essiun_wasm_bg.wasm?url")).default;
    await init({ module_or_path: wasmUrl });

    const handle = createHandler(
      (event) => self.postMessage(event),
      (board) => new EmulatorBridge(board),
    );

    self.postMessage({ type: "ready" } satisfies WorkerEvent);
    self.onmessage = (e: MessageEvent<WorkerCommand>) => handle(e.data);
  })();
}
