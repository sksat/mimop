import type { GpioSnapshot, WorkerCommand, WorkerEvent, SpeedTarget } from "./protocol";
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
  /** UI-5: integrated debug snapshot envelope (JSON string). */
  snapshot_all_json(): string;
  /** UI-6: GPIO output snapshot (JSON string, split-word). */
  gpio_snapshot_json(): string;
  free(): void;
}

type CreateEmulator = (board: string) => EmulatorBridgeLike;

const DEFAULT_BATCH_SIZE = 500_000;
const STATE_INTERVAL_MS = 50; // ~20Hz state updates
/**
 * UI-5: default subscription cadence for the debug snapshot envelope.
 * 250ms → 4Hz — kept well below the 20Hz state cadence so the JSON
 * build cost stays negligible even in unlimited speed mode.
 */
const DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT = 250;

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

  // UI-5: debug snapshot subscription state. Gate everything behind
  // `subscribed` so the hot path pays zero cost when the drawer is
  // closed. `lastWallTime = 0` on subscribe forces an immediate emit.
  let debugSnapshotSubscribed = false;
  let debugSnapshotIntervalMs = DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT;
  let lastDebugSnapshotWallTime = 0;

  /**
   * UI-5: emit one debug snapshot immediately (no interval guard).
   * Used by subscribe (fresh initial view), one-shot requests, and
   * step/pause fan-outs that must surface a coherent envelope after
   * discrete state changes.
   */
  function emitDebugSnapshotNow() {
    if (!emu) return;
    const data = emu.snapshot_all_json();
    const tick = emu.current_tick();
    lastDebugSnapshotWallTime = performance.now();
    post({ type: "debug_snapshot", tick, data });
  }

  /**
   * UI-5: throttled emit from inside the run loop. No-op unless the
   * caller has subscribed AND the interval has elapsed since the last
   * push. Cheap fast-path (one flag + one subtract) when idle.
   */
  function maybeEmitDebugSnapshot(now: number) {
    if (!debugSnapshotSubscribed || !emu) return;
    if (now - lastDebugSnapshotWallTime < debugSnapshotIntervalMs) return;
    lastDebugSnapshotWallTime = now;
    post({
      type: "debug_snapshot",
      tick: emu.current_tick(),
      data: emu.snapshot_all_json(),
    });
  }

  function readLedRgb() {
    const r = emu!.led_red_on();
    if (r === undefined) return undefined;
    return { r, g: emu!.led_green_on()!, b: emu!.led_blue_on()! };
  }

  /**
   * UI-6: read a GPIO snapshot for the current state/step_done post.
   *
   * Called only when we're about to send a state/step_done event
   * (~20 Hz max — the run loop's own STATE_INTERVAL_MS gate keeps this
   * off the hot path, so unlimited speed still doesn't pay for JSON
   * building every iteration). Returns `undefined` if the bridge
   * doesn't advertise a snapshot method (older test mocks) or the JSON
   * fails to parse — never throws.
   */
  function readGpioSnapshot(): GpioSnapshot | undefined {
    if (!emu || typeof emu.gpio_snapshot_json !== "function") return undefined;
    const raw = emu.gpio_snapshot_json();
    if (!raw) return undefined;
    try {
      return JSON.parse(raw) as GpioSnapshot;
    } catch {
      return undefined;
    }
  }

  function readState() {
    return {
      tick: emu!.current_tick(),
      ledOn: emu!.led_on(),
      ledRgb: readLedRgb(),
      halted: emu!.is_halted(),
      haltReason: emu!.halt_reason(),
      gpio: readGpioSnapshot(),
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
        gpio: readGpioSnapshot(),
      });
      // UI-5: surface a fresh envelope on the stall boundary so a
      // debugger looking at "why did it stop" sees consistent state.
      if (debugSnapshotSubscribed) emitDebugSnapshotNow();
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
        gpio: readGpioSnapshot(),
      });
      // UI-5: halt snapshot for post-mortem inspection.
      if (debugSnapshotSubscribed) emitDebugSnapshotNow();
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
        // UI-6: build the GPIO snapshot only on the ~20Hz state cadence,
        // never on every run_slice iteration — unlimited speed mode
        // otherwise pays the JSON build cost thousands of times/sec.
        gpio: readGpioSnapshot(),
      });
      lastStateWallTime = wallAfter;
    }

    // UI-5: interval-guarded debug snapshot emit. Kept off the `state`
    // event so existing consumers stay unaffected; runs at its own
    // (slower) cadence.
    maybeEmitDebugSnapshot(wallAfter);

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
          // UI-5 follow-up: previous firmware's envelope is now stale
          // (registers/DMA/PIO all reset). Push one fresh snapshot so the
          // DebugDrawer replaces it immediately instead of waiting for the
          // next interval tick or the first run/step.
          if (debugSnapshotSubscribed) emitDebugSnapshotNow();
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
          // UI-5: pause → deterministic idle state, ideal snapshot moment.
          if (debugSnapshotSubscribed) emitDebugSnapshotNow();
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
        // UI-5: single-step advances one instruction — the drawer wants
        // the freshest register view without waiting for the interval.
        if (debugSnapshotSubscribed) emitDebugSnapshotNow();
        break;
      }

      case "set_speed": {
        targetSpeed = cmd.target;
        break;
      }

      case "subscribe_debug_snapshot": {
        debugSnapshotSubscribed = true;
        if (typeof cmd.intervalMs === "number" && cmd.intervalMs > 0) {
          debugSnapshotIntervalMs = cmd.intervalMs;
        } else {
          debugSnapshotIntervalMs = DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT;
        }
        // Fresh snapshot on subscribe so the UI never renders an empty
        // panel while waiting for the first interval to elapse.
        if (emu) emitDebugSnapshotNow();
        break;
      }

      case "unsubscribe_debug_snapshot": {
        debugSnapshotSubscribed = false;
        // Reset the wall clock so a re-subscribe emits immediately
        // (the guard compares against `lastDebugSnapshotWallTime`).
        lastDebugSnapshotWallTime = 0;
        break;
      }

      case "request_debug_snapshot": {
        if (emu) emitDebugSnapshotNow();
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
