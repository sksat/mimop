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
   * WF-E: hand a chunk of RX bytes to the UART's virtual wire. The
   * emulator spreads their arrival over virtual time at the baud rate
   * the firmware programmed, so the worker no longer has to throttle.
   * Returns a JSON `UartRxPushSummary`.
   */
  push_uart_rx_bytes(port: number, data: Uint8Array): string;
  free(): void;
}

/**
 * WF-E: parsed form of the JSON summary `push_uart_rx_bytes` returns.
 * Mirrors `UartRxPushSummary` in `web/bindings/src/bridge.rs`.
 */
interface UartRxPushSummary {
  /** Bytes queued on the wire. */
  accepted: number;
  /** Bytes refused — always the tail of the chunk, order preserved. */
  rejected: number;
  /** Human-readable cause of the refusal, or null when all were taken. */
  reason: string | null;
  /** For a full wire queue: the virtual tick a slot frees up at. */
  retryTick: number | null;
  /** Whether re-offering the refused tail later can succeed. */
  retryable: boolean;
}

export interface ScenarioBridgeLike extends EmulatorBridgeLike {
  scenario_start(source: string, seed: string, limitTicks?: number): string;
  scenario_resume(maxTicks: number): string;
  scenario_stop(): string;
}

export interface ScenarioModule {
  create(board: string): ScenarioBridgeLike;
  compile(source: string): string;
  types(board: string): string;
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
 * WF-E: how many bytes to offer the emulator's RX wire per drain pass.
 * Matches `pl011::RX_PENDING_CAP`, the depth of the wire queue on the
 * other side — offering more would only be copied across the boundary
 * to be refused. The 64 KiB worker-side queue above still absorbs a
 * larger paste; it is handed over a wire-load at a time as the emulator
 * clocks the bytes in.
 */
const UART_RX_WIRE_CHUNK_BYTES = 512;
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
  loadScenarioModule?: () => Promise<ScenarioModule>,
) {
  let emu: EmulatorBridgeLike | null = null;
  let board = "";
  let scenarioBridge: ScenarioBridgeLike | null = null;
  let scenarioModulePromise: Promise<ScenarioModule> | null = null;
  let scenarioRunning = false;
  let scenarioLoadingGeneration: number | null = null;
  let scenarioGeneration = 0;
  let scenarioBatchSize = 10_000;
  const scenarioError = (message: string, epoch = uartEpoch) => {
    post({ type: "scenario_error", epoch, message });
  };
  function moduleOnce(): Promise<ScenarioModule> {
    if (!loadScenarioModule) {
      return Promise.reject(new Error("scenario module unavailable"));
    }
    if (!scenarioModulePromise) {
      scenarioModulePromise = loadScenarioModule().catch((error) => {
        scenarioModulePromise = null;
        throw error;
      });
    }
    return scenarioModulePromise;
  }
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
  /**
   * WF-G: generation counter for UART TX events, bumped on every
   * `load_elf` and `reset` command.
   *
   * `useEmulatorWorker.loadElf()` clears its terminals synchronously and
   * then posts `load_elf`, but any `uart` event this worker had already
   * handed to `postMessage` is still in flight: it lands on the main
   * thread *after* the clear and appends the previous firmware's tail to
   * a terminal that is supposed to be empty. Stamping each event with
   * the generation it was produced in lets the hook drop exactly those
   * — it counts both commands itself, so anything tagged with an
   * older generation is by definition pre-reset.
   *
   * The bump happens before the `!emu` guard, so the count tracks
   * commands sent, not successful loads. A failed `load_elf` or `reset`
   * must still advance with the hook or later bytes would be discarded.
   */
  let uartEpoch = 0;
  // Last successfully loaded firmware bytes for reset; init clears them.
  let lastGoodElf: Uint8Array | null = null;

  // UI-5: debug snapshot subscription state. Gate everything behind
  // `subscribed` so the hot path pays zero cost when the drawer is
  // closed. `lastWallTime = 0` on subscribe forces an immediate emit.
  let debugSnapshotSubscribed = false;
  let debugSnapshotIntervalMs = DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT;
  let lastDebugSnapshotWallTime = 0;

  /**
   * UI-7 / WF-E: pending UART RX bytes, keyed by port. Stored as chunks
   * (Uint8Array) with a per-port cursor pointing at the next byte to
   * ship. `pendingUartRxSize` is the total buffered byte count per port,
   * used to enforce `UART_RX_QUEUE_MAX_BYTES`.
   *
   * UI-7 drained this one byte per `run_slice` iteration, which made the
   * effective RX rate a function of the host's slice size (~4 ms/byte
   * paced, seconds per byte unlimited). WF-E moves the pacing into the
   * emulator, so this queue is now only a staging buffer for whatever
   * exceeds the wire's own depth.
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
   * WF-E: view the next contiguous run of pending bytes for `port`,
   * without consuming them (up to `max`). Contiguous because the queue
   * stores the original command payloads verbatim — a view into the
   * head chunk avoids copying on the common single-chunk path.
   */
  function peekPendingUartRx(port: number, max: number): Uint8Array | undefined {
    const q = pendingUartRx.get(port);
    if (!q || q.chunks.length === 0) return undefined;
    const first = q.chunks[0];
    return first.subarray(q.head, Math.min(first.length, q.head + max));
  }

  /**
   * WF-E: consume `n` bytes from the head of `port`'s queue, dropping
   * fully drained chunks and map entries so the queue does not
   * accumulate indefinitely.
   */
  function consumePendingUartRx(port: number, n: number) {
    const q = pendingUartRx.get(port);
    if (!q || n <= 0) return;
    q.head += n;
    const remaining = (pendingUartRxSize.get(port) ?? n) - n;
    if (q.chunks.length > 0 && q.head >= q.chunks[0].length) {
      q.chunks.shift();
      q.head = 0;
    }
    if (q.chunks.length === 0 || remaining <= 0) {
      pendingUartRx.delete(port);
      pendingUartRxSize.delete(port);
    } else {
      pendingUartRxSize.set(port, remaining);
    }
  }

  /** Discard every pending RX byte for `port`. */
  function dropPendingUartRx(port: number) {
    pendingUartRx.delete(port);
    pendingUartRxSize.delete(port);
  }

  /**
   * WF-E: parse the JSON summary `push_uart_rx_bytes` returns. A bridge
   * that fails to produce a parseable summary is treated as "took
   * nothing, permanently" so a malformed response can never spin the
   * drain loop forever on the same bytes.
   */
  function parseUartRxSummary(raw: string, chunkLen: number): UartRxPushSummary {
    try {
      const parsed = JSON.parse(raw) as Partial<UartRxPushSummary>;
      // A `typeof === "number"` test is not enough, because the clamp that
      // was meant to contain a bad value does not survive contact with the
      // interesting ones: `Math.min(Math.max(NaN, 0), n)` is NaN, which
      // poisons `head`/`pendingUartRxSize` in `consumePendingUartRx` and
      // wedges the port for the rest of the session (every later
      // comparison against a NaN cursor is false); `Math.min(1.5, n)` is
      // 1.5, which slides the cursor off a byte boundary; and `Infinity`
      // clamps to `chunkLen`, silently swallowing a whole chunk the
      // emulator never took. Only a non-negative integer is a count.
      const accepted = parsed.accepted;
      if (
        typeof accepted === "number" &&
        Number.isInteger(accepted) &&
        accepted >= 0
      ) {
        // The upper end still needs clamping: a bridge claiming it took
        // more than it was offered would desynchronise the cursor too.
        const takenCount = Math.min(accepted, chunkLen);
        return {
          accepted: takenCount,
          rejected: chunkLen - takenCount,
          reason: parsed.reason ?? null,
          retryTick: parsed.retryTick ?? null,
          retryable: parsed.retryable === true,
        };
      }
    } catch {
      // fall through
    }
    return {
      accepted: 0,
      rejected: chunkLen,
      reason: "UART RX push returned an unreadable summary",
      retryTick: null,
      retryable: false,
    };
  }

  /**
   * WF-E: hand every port's pending bytes to the emulator's RX wire.
   *
   * Called once per run-loop iteration and per manual step, exactly
   * where UI-7's one-byte drain used to sit — but the whole chunk goes
   * over at once now, because the emulator paces the arrivals itself in
   * virtual time. `batchSize` no longer sets the line rate.
   *
   * A refusal is either transient (the wire queue is full — keep the
   * tail and re-offer it next pass) or permanent (the receiver is off,
   * the baud generator is unprogrammed, the port does not exist). A
   * permanent refusal drops the port's queue and warns: holding the
   * bytes until the firmware happened to enable its UART would make
   * their arrival tick depend on host timing, which is precisely what
   * WF-E removes.
   *
   * Residual host coupling, stated honestly: within one wire-load the
   * spacing is pure virtual time, but the *seam* between consecutive
   * wire-loads of a >512 B paste still falls wherever the run loop
   * happens to iterate. Raising the wire depth would shrink that seam
   * at the cost of a longer virtual-time arrival tail that a paused
   * emulator would hold indefinitely; 512 B (16 × the PL011 RX FIFO)
   * is the chosen balance. Pastes at or below that size — every
   * interactive one — are entirely host-independent.
   *
   * `Array.from(...)` freezes the port list before the map is mutated.
   */
  function drainPendingUartRx() {
    if (!emu || pendingUartRx.size === 0) return;
    for (const port of Array.from(pendingUartRx.keys())) {
      const chunk = peekPendingUartRx(port, UART_RX_WIRE_CHUNK_BYTES);
      if (!chunk || chunk.length === 0) continue;
      const summary = parseUartRxSummary(
        emu.push_uart_rx_bytes(port, chunk),
        chunk.length,
      );
      consumePendingUartRx(port, summary.accepted);
      if (summary.rejected > 0 && !summary.retryable) {
        const dropped = pendingUartRxSize.get(port) ?? 0;
        dropPendingUartRx(port);
        post({
          type: "warning",
          epoch: uartEpoch,
          message: `push_uart_rx: port ${port} rejected ${dropped} B — ${summary.reason ?? "unknown reason"}`,
        });
      }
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
        // WF-G: `epoch` is the load generation these bytes were drained
        // in; the hook discards anything older than the load it last
        // requested. See `uartEpoch`.
        post({ type: "uart", port, data: uart, epoch: uartEpoch });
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
        epoch: uartEpoch,
      });
    }
  }

  function stopScheduling() {
    running = false;
    if (timerId !== null) clearTimeout(timerId);
    timerId = null;
    zeroDelayScheduler.cancel();
  }

  function postPausedState() {
    if (!emu) {
      return;
    }
    drainUart();
    drainRtt();
    post({
      type: "state",
      ...readState(),
      running: false,
      speed: undefined,
      targetSpeed,
    });
    if (debugSnapshotSubscribed) {
      emitDebugSnapshotNow();
    }
  }

  function finishScenario(result: Record<string, unknown>) {
    scenarioRunning = false;
    stopScheduling();
    drainUart();
    drainRtt();
    post({
      type: "scenario_done",
      epoch: uartEpoch,
      passed: result.passed === true,
      tick: Number(result.tick),
      outcome: result.outcome,
      text: String(result.text ?? ""),
      log: Array.isArray(result.log) ? result.log : [],
    });
    post({
      type: "state",
      ...readState(),
      running: false,
      speed: undefined,
      targetSpeed,
    });
    if (debugSnapshotSubscribed) {
      emitDebugSnapshotNow();
    }
  }

  function scenarioIteration() {
    if (!scenarioRunning || !scenarioBridge || !emu) {
      return;
    }
    const before = performance.now();
    const previousTick = emu.current_tick();
    try {
      const result = JSON.parse(
        scenarioBridge.scenario_resume(scenarioBatchSize),
      ) as Record<string, unknown>;
      if (result.status === "done") {
        finishScenario(result);
        return;
      }
      if (result.status !== "running") {
        throw new Error(`unexpected scenario status ${String(result.status)}`);
      }
      const after = performance.now();
      const tick = Number(result.tick);
      if (after - lastStateWallTime >= STATE_INTERVAL_MS) {
        drainUart();
        drainRtt();
        post({ type: "scenario_progress", epoch: uartEpoch, tick });
        post({
          type: "state",
          ...readState(),
          running: false,
          speed: undefined,
          targetSpeed,
        });
        lastStateWallTime = after;
      }
      maybeEmitDebugSnapshot(after);
      const next = computeNextBatch({
        wallElapsedMs: after - before,
        ticksExecuted: tick - previousTick,
        sysClkHz: cachedSysClkHz,
        targetSpeed,
        currentBatchSize: scenarioBatchSize,
      });
      scenarioBatchSize = next.batchSize;
      if (next.sleepMs === 0 && targetSpeed === "unlimited") {
        zeroDelayScheduler.schedule(scenarioIteration);
      } else {
        timerId = setTimeout(scenarioIteration, next.sleepMs);
      }
    } catch (error) {
      scenarioRunning = false;
      stopScheduling();
      // The bridge refuses Run/Step/load while its run is active, so release
      // it; a trapped wasm instance may throw again, which changes nothing.
      try {
        scenarioBridge.scenario_stop();
      } catch {
        // Best effort only.
      }
      scenarioError(String(error));
      postPausedState();
    }
  }

  async function startScenario(source: string, seed: string, limitTicks?: number) {
    if (scenarioRunning || scenarioLoadingGeneration !== null) {
      return;
    }
    if (!lastGoodElf || !emu) {
      scenarioError("No firmware loaded for scenario");
      return;
    }
    const generation = ++scenarioGeneration;
    scenarioLoadingGeneration = generation;
    try {
      const module = await moduleOnce();
      if (generation !== scenarioGeneration || !emu) {
        return;
      }
      // Rejected scripts must not reset the board, stop a free run or
      // clear the terminals, so compile before the transition.
      const compiled = JSON.parse(module.compile(source)) as {
        ok?: boolean;
        diagnostics?: unknown[];
      };
      if (compiled.ok !== true) {
        post({
          type: "scenario_compile_error",
          epoch: uartEpoch,
          diagnostics: Array.isArray(compiled.diagnostics) ? compiled.diagnostics : [],
        });
        return;
      }
      let candidate = scenarioBridge;
      if (!candidate) {
        candidate = module.create(board);
        try {
          candidate.load_elf(lastGoodElf);
        } catch (error) {
          candidate.free();
          throw error;
        }
      }
      stopScheduling();
      clearPendingUartRx();
      if (candidate !== emu) {
        emu.free();
        emu = candidate;
        scenarioBridge = candidate;
      }
      // scenario_start reloads firmware; the transition begins a fresh UART generation.
      uartEpoch += 1;
      discardAllUartTx();
      emu.drain_rtt_string();
      const result = JSON.parse(
        candidate.scenario_start(source, seed, limitTicks),
      ) as Record<string, unknown>;
      if (result.status === "compile_error") {
        post({
          type: "scenario_compile_error",
          epoch: uartEpoch,
          diagnostics: Array.isArray(result.diagnostics) ? result.diagnostics : [],
        });
        postPausedState();
      } else if (result.status === "done") {
        post({ type: "scenario_started", epoch: uartEpoch });
        finishScenario(result);
      } else if (result.status === "running") {
        scenarioRunning = true;
        scenarioBatchSize = 10_000;
        lastStateWallTime = performance.now();
        post({ type: "scenario_started", epoch: uartEpoch });
        post({
          type: "state",
          ...readState(),
          running: false,
          speed: undefined,
          targetSpeed,
        });
        zeroDelayScheduler.schedule(scenarioIteration);
      } else {
        throw new Error(`unexpected scenario status ${String(result.status)}`);
      }
    } catch (error) {
      if (generation === scenarioGeneration) {
        scenarioError(String(error));
        if (!running) {
          postPausedState();
        }
      }
    } finally {
      if (scenarioLoadingGeneration === generation) {
        scenarioLoadingGeneration = null;
      }
    }
  }

  function runIteration() {
    if (!emu || !running) return;

    // WF-E: offer the pending RX bytes before `run_slice`, so the slice
    // we are about to execute is the one that clocks them in. The
    // emulator spaces the arrivals one frame time apart at the
    // firmware-programmed baud — the cadence is no longer a function of
    // `batchSize` (UI-7's one-byte-per-iteration throttle made it one).
    drainPendingUartRx();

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

  function loadElf(data: Uint8Array) {
    ++scenarioGeneration;
    // WF-G: both load_elf and reset count here, before the emulator check.
    uartEpoch += 1;
    if (!emu) {
      post({ type: "error", message: "emulator not initialized" });
      return;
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
      emu.load_elf(data);
      lastGoodElf = new Uint8Array(data);
      post({
        type: "load_done",
        rtt: emu.is_rp2040() ? emu.has_rtt() : null,
      });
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
  }

  return function handle(cmd: WorkerCommand) {
    if (scenarioRunning && [
      "run", "pause", "step", "reset", "load_elf", "push_uart_rx", "scenario_run",
    ].includes(cmd.type)) {
      post({
        type: "warning",
        epoch: uartEpoch,
        message: `${cmd.type}: scenario owns the emulator until Stop`,
      });
      return;
    }
    switch (cmd.type) {
      case "scenario_run": {
        void startScenario(cmd.source, cmd.seed, cmd.limitTicks);
        break;
      }
      case "scenario_stop": {
        ++scenarioGeneration;
        scenarioLoadingGeneration = null;
        if (scenarioRunning && scenarioBridge) {
          const result = JSON.parse(scenarioBridge.scenario_stop()) as { tick?: number };
          scenarioRunning = false;
          stopScheduling();
          drainUart();
          drainRtt();
          post({
            type: "scenario_stopped",
            epoch: uartEpoch,
            tick: result.tick ?? emu!.current_tick(),
          });
          postPausedState();
        }
        break;
      }
      case "scenario_compile": {
        const requestEpoch = uartEpoch;
        void moduleOnce()
          .then((module) => {
            const result = JSON.parse(module.compile(cmd.source)) as {
              diagnostics?: unknown[];
            };
            post({
              type: "scenario_compiled",
              epoch: requestEpoch,
              requestId: cmd.requestId,
              diagnostics: result.diagnostics ?? [],
            });
          })
          .catch((error) => scenarioError(String(error), requestEpoch));
        break;
      }
      case "scenario_types": {
        const requestEpoch = uartEpoch;
        void moduleOnce()
          .then((module) => post({
            type: "scenario_types",
            epoch: requestEpoch,
            dts: module.types(board),
          }))
          .catch((error) => scenarioError(String(error), requestEpoch));
        break;
      }
      case "init": {
        try {
          board = cmd.board;
          emu = createEmulator(cmd.board);
          lastGoodElf = null;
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
        loadElf(cmd.data);
        break;
      }
      case "reset": {
        if (!lastGoodElf) {
          post({ type: "error", message: "No firmware loaded to reset" });
          break;
        }
        loadElf(lastGoodElf);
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
        // WF-E: a paste buffered while the emulator was paused is put on
        // the wire here; single-stepping then advances virtual time
        // towards the arrival ticks the emulator assigned.
        drainPendingUartRx();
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
            epoch: uartEpoch,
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
            epoch: uartEpoch,
            message: "push_uart_rx: emulator not initialized (dropped)",
          });
          break;
        }
        // WF-G: the TX side drains exactly `uartPorts`; the RX side only
        // checked the u8 range, so a push to a port the board does not
        // have was queued, handed to the bridge, refused there, and
        // reported as a bridge-level rejection ("port does not exist")
        // one drain pass later — or, before WF-E, dropped in silence.
        // Rejecting it here keeps the two directions describing the same
        // set of UARTs and names the real cause. Checked after the `emu`
        // guard because `uartPorts` is only meaningful once `init` has
        // resolved the board.
        if (!uartPorts.includes(cmd.port)) {
          post({
            type: "warning",
            epoch: uartEpoch,
            message: `push_uart_rx: port ${cmd.port} not available on this board (has ${uartPorts.join(", ")})`,
          });
          break;
        }
        const port = cmd.port;
        const current = pendingUartRxSize.get(port) ?? 0;
        const remaining = UART_RX_QUEUE_MAX_BYTES - current;
        if (remaining <= 0) {
          post({
            type: "warning",
            epoch: uartEpoch,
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
            epoch: uartEpoch,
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
      async () => {
        const scenario = await import("essiun-wasm-scenario");
        const scenarioUrl = (
          await import("essiun-wasm-scenario/essiun_wasm_scenario_bg.wasm?url")
        ).default;
        await scenario.default({ module_or_path: scenarioUrl });
        return {
          create: (board: string) => new scenario.EmulatorBridge(board),
          compile: (source: string) =>
            scenario.EmulatorBridge.scenario_compile(source),
          types: scenario.scenario_types,
        };
      },
    );

    self.postMessage({ type: "ready" } satisfies WorkerEvent);
    self.onmessage = (e: MessageEvent<WorkerCommand>) => handle(e.data);
  })();
}
