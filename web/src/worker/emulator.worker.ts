import type { GpioSnapshot, WorkerCommand, WorkerEvent, SpeedTarget } from "./protocol";
import { uartPortsForBoard } from "../boards";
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
  /**
   * WF-D: drain the specified UART's TX buffer as a string. `port` is
   * required — a defaulted port would silently route UART1 output into
   * the UART0 terminal. Mirrors {@link push_uart_rx}: RP2040 / RP2350
   * boards expose 0 and 1, Arduino UNO only 0, and any other port
   * drains to `""` instead of throwing.
   */
  drain_uart_tx_string(port: number): string;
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
  /**
   * UI-7: inject one byte into the specified UART's RX FIFO. The
   * worker drains its per-port pending queue one byte at a time to
   * respect the underlying hardware FIFO depths (PL011: 32, AVR: 2).
   * Unknown ports are silently ignored at the board layer.
   */
  push_uart_rx(port: number, byte: number): void;
  free(): void;
}

type CreateEmulator = (board: string) => EmulatorBridgeLike;

const DEFAULT_BATCH_SIZE = 500_000;
const STATE_INTERVAL_MS = 50; // ~20Hz state updates
/**
 * UI-7: per-port cap on the pending UART RX byte queue. 64 KiB is
 * generous for interactive paste scenarios yet firmly bounded so a
 * misbehaving UI can't force unbounded worker growth. When exceeded,
 * additional bytes from the offending command are dropped and one
 * warning is posted.
 */
const UART_RX_QUEUE_MAX_BYTES = 64 * 1024;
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
  /**
   * WF-D: UART ports to drain, resolved once from the board id at
   * `init`. Resolving per drain would mean a table lookup on the
   * ~20 Hz state path for no benefit — the board cannot change without
   * a fresh worker (`useEmulatorWorker` keys its effect on `board`).
   * The `[0]` seed only ever applies before `init`, when `emu` is null
   * and nothing drains anyway.
   */
  let uartPorts: readonly number[] = [0];

  // UI-5: debug snapshot subscription state. Gate everything behind
  // `subscribed` so the hot path pays zero cost when the drawer is
  // closed. `lastWallTime = 0` on subscribe forces an immediate emit.
  let debugSnapshotSubscribed = false;
  let debugSnapshotIntervalMs = DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT;
  let lastDebugSnapshotWallTime = 0;

  /**
   * UI-7: pending UART RX bytes, keyed by port. Stored as chunks
   * (Uint8Array) with a per-port cursor pointing at the next byte to
   * ship. We consume one byte per `run_slice` iteration (or per step /
   * pending drain) so the SoC's RX FIFO never overflows from a bulk
   * paste. `pendingUartRxSize` is the total buffered byte count per
   * port used to enforce `UART_RX_QUEUE_MAX_BYTES`.
   */
  const pendingUartRx: Map<
    number,
    { chunks: Uint8Array[]; head: number }
  > = new Map();
  const pendingUartRxSize: Map<number, number> = new Map();

  /** UI-7: reset every port's pending RX queue (called on load_elf). */
  function clearPendingUartRx() {
    pendingUartRx.clear();
    pendingUartRxSize.clear();
  }

  /**
   * UI-7: pop one pending RX byte for `port` (returns undefined when
   * the queue is empty). Advances the head cursor, keeps
   * `pendingUartRxSize` in sync, and drops fully drained chunks / map
   * entries so the queue does not accumulate indefinitely.
   */
  function popPendingUartRxByte(port: number): number | undefined {
    const q = pendingUartRx.get(port);
    if (!q || q.chunks.length === 0) return undefined;
    const first = q.chunks[0];
    const byte = first[q.head++];
    const remaining = (pendingUartRxSize.get(port) ?? 1) - 1;
    if (q.head >= first.length) {
      q.chunks.shift();
      q.head = 0;
    }
    if (q.chunks.length === 0) {
      pendingUartRx.delete(port);
      pendingUartRxSize.delete(port);
    } else {
      pendingUartRxSize.set(port, remaining);
    }
    return byte;
  }

  /**
   * UI-7: attempt to drain one pending RX byte for every port with a
   * non-empty queue. Called from the run loop (once per iteration) and
   * the step handler so a paste of N bytes takes at least N ticks to
   * settle. `Array.from(...)` freezes the port list before we mutate
   * the map so we don't tickle the "delete during iteration" edge.
   * No-op when the emulator has not been created yet (the caller
   * `runIteration` also guards `!emu`).
   */
  function drainPendingUartRxOneByte() {
    if (!emu || pendingUartRx.size === 0) return;
    const ports = Array.from(pendingUartRx.keys());
    for (const port of ports) {
      const byte = popPendingUartRxByte(port);
      if (byte !== undefined) emu.push_uart_rx(port, byte);
    }
  }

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

  /**
   * WF-D: drain every UART the board exposes and post one `uart` event
   * per port that produced bytes.
   *
   * One boundary crossing per port per drain — `drain_uart_tx_string`
   * has no "which ports have data" query, so there is nothing to skip
   * on the wasm side. What we do skip is the `postMessage`: an empty
   * drain posts nothing, so an idle UART1 costs a string compare rather
   * than a structured-clone round trip on every 20 Hz state tick.
   */
  function drainUart() {
    for (const port of uartPorts) {
      const uart = emu!.drain_uart_tx_string(port);
      if (uart.length > 0) {
        post({ type: "uart", port, data: uart });
      }
    }
  }

  /**
   * WF-D: discard buffered TX on every port without posting it.
   *
   * Used by `load_elf`, where the leftover bytes belong to the previous
   * firmware and the frontend has already cleared its terminals. This
   * must cover all ports, not just UART0: a stale UART1 tail would
   * otherwise survive the reload and prepend itself to the new
   * firmware's first output. Symmetric with `clearPendingUartRx()` on
   * the RX side.
   */
  function discardAllUartTx() {
    for (const port of uartPorts) {
      emu!.drain_uart_tx_string(port);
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

    // UI-7: staged 1-byte-per-iteration RX delivery. Doing this before
    // `run_slice` gives the SoC's UART peripheral one full slice to
    // consume the byte, matching the "drain-as-you-go" pattern of
    // real hardware. Wall-clock rate limiting is deliberately avoided
    // (non-deterministic across tabs); the tick-based cadence is set
    // by the caller's batch/slice size.
    drainPendingUartRxOneByte();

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
          // WF-D: resolve the board's UART port list before anything can
          // drain. Only reached when construction succeeded, so a bogus
          // board id never installs a port list.
          uartPorts = uartPortsForBoard(cmd.board);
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
        discardAllUartTx();
        emu.drain_rtt_string();
        // UI-8 follow-up: pre-clear pending RX unconditionally. The
        // Rust bridge (`EmulatorBridge::load_elf`) re-creates the
        // board BEFORE parsing the firmware, so even a parse failure
        // leaves the emulator state blank-reset — any queued bytes
        // were addressed to the previous firmware and must never leak
        // into the freshly booted (or blank) one. This matches the
        // stale-input leak guard UI-7 established.
        clearPendingUartRx();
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
        // UI-7: step also honours the 1-byte staged delivery so a paste
        // buffered while the emulator was paused surfaces one byte per
        // manual step.
        drainPendingUartRxOneByte();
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
        // UI-8 nit (2): no need to reset `lastDebugSnapshotWallTime`
        // here — the subscribe handler always calls
        // `emitDebugSnapshotNow()` explicitly (which sets the wall
        // time), and `maybeEmitDebugSnapshot` is gated on
        // `debugSnapshotSubscribed` so a stale value can never leak
        // an unwanted emit while unsubscribed.
        break;
      }

      case "request_debug_snapshot": {
        if (emu) emitDebugSnapshotNow();
        break;
      }

      case "push_uart_rx": {
        // UI-7: validate first so a bogus main-thread command surfaces
        // as a warning instead of silently disappearing (the Rust
        // bridge / board layer would also drop it, but silently).
        if (
          typeof cmd.port !== "number" ||
          !Number.isInteger(cmd.port) ||
          cmd.port < 0 ||
          cmd.port > 255
        ) {
          post({
            type: "warning",
            message: `push_uart_rx: invalid port ${String(cmd.port)} (expected integer 0..255)`,
          });
          break;
        }
        if (!(cmd.data instanceof Uint8Array) || cmd.data.length === 0) {
          // Empty buffer is a no-op — sending an "empty line" is
          // permitted via the line-ending selector but arrives as at
          // least one byte (e.g. \n), never a zero-length Uint8Array.
          break;
        }
        if (!emu) {
          post({
            type: "warning",
            message: "push_uart_rx: emulator not initialized (dropped)",
          });
          break;
        }
        const port = cmd.port;
        const current = pendingUartRxSize.get(port) ?? 0;
        const remaining = UART_RX_QUEUE_MAX_BYTES - current;
        if (remaining <= 0) {
          post({
            type: "warning",
            message: `push_uart_rx: port ${port} queue full (${UART_RX_QUEUE_MAX_BYTES} B cap), ${cmd.data.length} B dropped`,
          });
          break;
        }
        // Trim on overflow rather than reject the whole chunk — a
        // paste that just barely exceeds the cap still delivers the
        // leading bytes so the user's intent is not entirely lost.
        const accepted =
          cmd.data.length <= remaining
            ? cmd.data
            : cmd.data.subarray(0, remaining);
        let entry = pendingUartRx.get(port);
        if (!entry) {
          entry = { chunks: [], head: 0 };
          pendingUartRx.set(port, entry);
        }
        entry.chunks.push(accepted);
        pendingUartRxSize.set(port, current + accepted.length);
        if (accepted.length < cmd.data.length) {
          post({
            type: "warning",
            message: `push_uart_rx: port ${port} queue overflow (${cmd.data.length - accepted.length} B dropped, ${UART_RX_QUEUE_MAX_BYTES} B cap)`,
          });
        }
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
