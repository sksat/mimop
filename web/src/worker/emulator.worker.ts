import { usbInputs } from "../recording/usb";
import { parseBusComponents } from "../connected/busComponents";
import type { BoardInputAction, GpioSnapshot, SpeedTarget } from "../session/protocol";
import wasmUrl from "mimop-wasm/mimop_wasm_bg.wasm?url";
import type { LoadFailed, MemberCommand, OpenNetwork, ProjectRead, ReadProject, WorkerCommand, WorkerEvent } from "./protocol";
import { createNetworkHandler, type NetworkBridgeLike } from "./network";
import { fetchNewFile } from "./fetchNewFile";
import { createPressQueue, MIN_PRESS_SECONDS } from "./presses";
import { uartPortsForBoard } from "../boards";
import { createScenarioSession } from "./scenarioSession";
import { Pacer } from "./speed-control";
import type { Scheduler } from "./scheduler";
import { createMessageChannelScheduler } from "./scheduler";
import { EMPTY_INPUT_CAPABILITIES, parseInputCapabilities } from "../recording/types";
import { parseBootConfig, parseLiveBoot, parseRomInfo, parseStateRequirements } from "../boot/bootConfig";

function snapshotError(error: unknown) {
  return String(error).replace(/\bState\b/g, "Snapshot").replace(/\bstate\b/g, "snapshot");
}

/** Minimal interface for the EmulatorBridge (for testability). */
export interface EmulatorBridgeLike {
  set_boot_rom?(data: Uint8Array): string;
  clear_boot_rom?(): void;
  set_fixed_sys_clock?(fixed: boolean): void;
  bus_component_support?(): boolean;
  set_components?(specs: string): void;
  set_components_with_image?(specs: string, image: Uint8Array): void;
  changed_frame?(): Uint8Array | undefined;
  bus_components_json?(): string;
  set_mmio_policy?(policy: string): void;
  boot_info_json?(): string;
  mmio_policy?(): string | undefined;
  config_json?(): string;
  lenient_mmio_warning_count?(): number;
  lenient_mmio_warnings_json?(start: number): string;
  state_requirements_json?(data: Uint8Array): string;
  load_elf(data: Uint8Array): void;
  boot_drive?(): string | undefined;
  held_pins?(): string[];
  copy_uf2?(data: Uint8Array): boolean;
  save_state(compressed: boolean): Uint8Array;
  restore_state(data: Uint8Array): void;
  attach_firmware(data: Uint8Array): boolean;
  input_capabilities_json(): string;
  usb_state_json(): string | undefined;
  usb_peer?(spec: string, bytes: Uint8Array): void;
  usb_cable(plugged: boolean): void;
  usb_dtr(high: boolean): void;
  usb_serial(data: Uint8Array): number;
  drain_usb_tx_bytes(): Uint8Array;
  drain_usb_recording(): string;
  drive_gpio(pin: number, level: number): void;
  set_button(name: string, pressed: boolean): void;
  spi_transfer?(transfer: string): void;
  i2c_transfer?(transfer: string): void;
  take_spi_result?(): string;
  take_i2c_result?(): string;
  set_adc_millivolts(channel: number, mv: number): void;
  board_reset(): void;
  step_one(): boolean;
  step_batch(n: number): number;
  run_slice(max_ticks: number): number;
  is_halted(): boolean;
  halt_reason(): string | undefined;
  current_tick(): number;
  /**
   * WF-D: drain the specified UART's TX buffer as bytes. `port` is
   * required — a defaulted port would silently route UART1 output into
   * the UART0 terminal. Mirrors {@link push_uart_rx}: RP2040 / RP2350
   * boards expose 0 and 1, Arduino UNO only 0, and any other port
   * drains to an empty array instead of throwing.
   */
  drain_uart_tx_bytes(port: number): Uint8Array;
  poll_rtt(): void;
  drain_rtt_bytes(): Uint8Array;
  drain_rtt_string(): string;
  has_rtt(): boolean;
  has_defmt(): boolean;
  is_rp2040(): boolean;
  led_mask?(): number | undefined;
  led_on(): boolean | undefined;
  led_red_on(): boolean | undefined;
  led_green_on(): boolean | undefined;
  led_blue_on(): boolean | undefined;
  sys_clk_hz(): number;
  /** UI-5: integrated debug snapshot envelope (JSON string). */
  snapshot_all_json(): string;
  /** UI-6: GPIO output snapshot (JSON string, split-word). */
  gpio_snapshot_json(): string;
  host_gpio_drives_json(): string;
  ethernet_cable?(): boolean | undefined;
  set_ethernet_cable?(plugged: boolean): void;
  drain_ethernet_frames?(): Uint8Array;
  host_adc_inputs_json?(): string;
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
  emit: (event: WorkerEvent, transfer: Transferable[] | undefined, epoch: number) => void,
  createEmulator: CreateEmulator,
  loadScenarioModule?: () => Promise<ScenarioModule>,
) {
  let emu: EmulatorBridgeLike | null = null;
  let board = "";
  let running = false;
  let warningCursor = 0;
  let liveMmio = "strict";
  let bootRomBytes: Uint8Array | null = null;
  let staged: EmulatorBridgeLike | null = null;
  let interactive = false;
  let display = false;
  let inFlight = false;
  let spare: ArrayBuffer | undefined;
  let nextFrame = 0;
  let deferred: ReturnType<typeof setTimeout> | undefined;
  function pollFrame() {
    if (!firmwareLoaded || !display || !emu || inFlight || deferred !== undefined) return;
    const now = performance.now();
    if (now < nextFrame) {
      deferred = setTimeout(() => { deferred = undefined; pollFrame(); }, Math.ceil(nextFrame - now));
      return;
    }
    nextFrame = now + 1000 / 60;
    const data = emu.changed_frame?.();
    if (!data) return;
    const header = new DataView(data.buffer, data.byteOffset);
    const size = data.length - 5;
    const buffer = spare?.byteLength === size ? spare : new ArrayBuffer(size);
    spare = undefined;
    new Uint8Array(buffer).set(data.subarray(5));
    inFlight = true;
    post({ type: "frame", width: header.getUint16(0,true), height: header.getUint16(2,true), flags: data[4], epoch: generation, buffer }, [buffer]);
  }
  let hasBusComponents = false;
  function postBusComponents(force = false) {
    pollFrame();
    if (!emu || (!force && !hasBusComponents)) return;
    const supported = emu.bus_component_support?.() ?? false;
    const componentStatus = supported && hasBusComponents ? parseBusComponents(emu.bus_components_json!()) : [];
    post({ type: "bus_components", epoch: generation, supported, componentStatus });
  }
  function postBootConfig() {
    if (!emu?.config_json || !emu.boot_info_json) return;
    liveMmio = emu.mmio_policy?.() ?? "strict";
    const config = parseBootConfig(emu.config_json());
    display = config.components.some(s => s.startsWith("st7789,"));
    interactive = display || config.components.some(s => /^(joystick|button),/.test(s));
    hasBusComponents = config.components.some(s => !/^(led|joystick|button|ws2812),/.test(s));
    post({ type: "boot_config", epoch: generation, config, live: parseLiveBoot(emu.boot_info_json(), liveMmio) });
  }
  function pollMmioWarnings() {
    if (liveMmio !== "lenient" || !emu?.lenient_mmio_warning_count || !emu.lenient_mmio_warnings_json) return;
    const count = emu.lenient_mmio_warning_count();
    if (count <= warningCursor) return;
    const start = warningCursor;
    const warnings = JSON.parse(emu.lenient_mmio_warnings_json(start)) as string[];
    warningCursor = count;
    post({ type: "mmio_warnings", epoch: generation, start, warnings });
  }
  let timerId: ReturnType<typeof setTimeout> | null = null;
  let targetSpeed: SpeedTarget = "unlimited";
  let batchSize = DEFAULT_BATCH_SIZE;
  const pacer = new Pacer();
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
  let generation = 0;
  function post(event: WorkerEvent, transfer?: Transferable[]) {
    emit(event, transfer, "epoch" in event ? event.epoch ?? generation : generation);
  }
  // Last successfully loaded firmware bytes for reset; init clears them.
  let lastGoodElf: Uint8Array | null = null;
  let lastGoodElfName: string | null = null;
  let firmwareLoaded = false;
  // Inputs made by hand while no firmware is loaded, by pin or channel.
  const idleInputs = new Map<string, BoardInputAction>();
  const presses = createPressQueue((action) => {
    try {
      applyInput(action);
    } catch (error) {
      post({ type: "warning", epoch: generation, message: `board_input: ${String(error)}` });
    }
  }, () => MIN_PRESS_SECONDS * cachedSysClkHz);
  const scenario = createScenarioSession({
    post, loadScenarioModule, now: () => performance.now(),
    get emu() { return emu; }, set emu(value) { emu = value; },
    get board() { return board; },
    get generation() { return generation; }, set generation(value) { generation = value; },
    get lastGoodElf() { return lastGoodElf; },
    get bootRomBytes() { return bootRomBytes; },
    postBootConfig, postBusComponents, pollMmioWarnings, resetWarningCursor: () => { warningCursor = 0; },
    get running() { return running; },
    get timerId() { return timerId; }, set timerId(value) { timerId = value; },
    get targetSpeed() { return targetSpeed; },
    get cachedSysClkHz() { return cachedSysClkHz; },
    get lastStateWallTime() { return lastStateWallTime; },
    set lastStateWallTime(value) { lastStateWallTime = value; },
    get zeroDelayScheduler() { return zeroDelayScheduler; },
    get debugSnapshotSubscribed() { return debugSnapshotSubscribed; },
    stopScheduling, drainUart, drainRtt, readState, emitDebugSnapshotNow,
    maybeEmitDebugSnapshot, postPausedState, clearPendingUartRx, discardAllUartTx,
  });

  // UI-5: debug snapshot subscription state. Gate everything behind
  // `subscribed` so the hot path pays zero cost when the drawer is
  // closed. `lastWallTime = 0` on subscribe forces an immediate emit.
  let debugSnapshotSubscribed = false;
  let debugSnapshotIntervalMs = DEBUG_SNAPSHOT_INTERVAL_MS_DEFAULT;
  let lastDebugSnapshotWallTime = 0;

  /**
   * UI-7 / WF-E: pending UART RX bytes, keyed by port, at most
   * `UART_RX_QUEUE_MAX_BYTES` each. Keystrokes queued between two slices
   * reach the wire together.
   *
   * UI-7 drained this one byte per `run_slice` iteration, which made the
   * effective RX rate a function of the host's slice size (~4 ms/byte
   * paced, seconds per byte unlimited). WF-E moves the pacing into the
   * emulator, so this queue is now only a staging buffer for whatever
   * exceeds the wire's own depth.
   */
  const pendingUartRx: Map<number, Uint8Array> = new Map();
  let pendingUsb = new Uint8Array();

  /** UI-7: reset every port's pending RX queue (called on load_elf). */
  function clearPendingUartRx() {
    pendingUartRx.clear();
    pendingUsb = new Uint8Array();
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
      // poisons the queue in `drainPendingUartRx` and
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
    for (const [port, pending] of Array.from(pendingUartRx)) {
      const chunk = pending.subarray(0, UART_RX_WIRE_CHUNK_BYTES);
      const appliedTick = emu.current_tick();
      const summary = parseUartRxSummary(
        emu.push_uart_rx_bytes(port, chunk),
        chunk.length,
      );
      const rest = pending.subarray(summary.accepted);
      if (rest.length > 0) pendingUartRx.set(port, rest);
      else pendingUartRx.delete(port);
      if (summary.accepted > 0) post({ type: "input_applied", epoch: generation, entry: { tick: appliedTick, action: { kind: "uart", port, bytes: Array.from(chunk.subarray(0, summary.accepted)) } } });
      if (summary.rejected > 0 && !summary.retryable) {
        const dropped = rest.length;
        pendingUartRx.delete(port);
        post({
          type: "warning",
          epoch: generation,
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

  let lastMbps = 0;
  function readIndicators() {
    // Match EmulatorBridge::led_mask. Sample only when publishing state.
    const packed = emu!.led_mask?.();
    const ledMask = packed === undefined ? undefined : packed & 0xff;
    const linkMbps = (packed ?? 0) >>> 8;
    const bootDrive = emu!.boot_drive?.() ?? null;
    const heldPins = emu!.held_pins?.() ?? [];
    if (linkMbps === lastMbps) return { ledMask, bootDrive, heldPins };
    lastMbps = linkMbps;
    return { ledMask, linkMbps, bootDrive, heldPins };
  }

  function readState() {
    return {
      tick: emu!.current_tick(),
      ledOn: emu!.led_on(),
      ledRgb: readLedRgb(),
      ...readIndicators(),
      halted: emu!.is_halted(),
      haltReason: emu!.halt_reason(),
      gpio: readGpioSnapshot(),
    };
  }

  /**
   * WF-D: drain every UART the board exposes and post one `uart` event
   * per port that produced bytes.
   *
   * One boundary crossing per port per drain — `drain_uart_tx_bytes`
   * has no "which ports have data" query, so there is nothing to skip
   * on the wasm side. What we do skip is the `postMessage`: an empty
   * drain posts nothing, so an idle UART1 costs a length check rather
   * than a structured-clone round trip on every 20 Hz state tick.
   */
  function drainUart() {
    if (usbCable) updateUsb();
    const bytes = inputCapabilities?.ethernet ? emu!.drain_ethernet_frames?.() : undefined;
    if (bytes?.length) post({ type: "ethernet_frames", epoch: generation, bytes });
    for (const port of uartPorts) {
      const uart = emu!.drain_uart_tx_bytes(port);
      if (uart.length > 0) {
        // WF-G: `epoch` is the load generation these bytes were drained
        // in; the hook discards anything older than the load it last
        // requested. See `generation`.
        post({ type: "uart", port, data: uart, epoch: generation }, [uart.buffer]);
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
    if (inputCapabilities?.ethernet) emu!.drain_ethernet_frames?.();
    for (const port of uartPorts) {
      emu!.drain_uart_tx_bytes(port);
    }
  }

  let usbCable = false;
  let lastUsb: string | undefined;
  function updateUsb() {
    if (!inputCapabilities?.usb || !emu) return;
    const state = emu.usb_state_json();
    if (state && state !== lastUsb) {
      lastUsb = state;
      const usb = JSON.parse(state);
      usbCable = usb.cable;
      post({ type: "usb_state", epoch: generation, usb });
    }
    const data = emu.drain_usb_tx_bytes();
    if (data.length) post({ type: "usb_tx", epoch: generation, data }, [data.buffer]);
  }

  /** Offers input beyond the queue of the USB host again before each slice. */
  function drainPendingUsb() {
    if (!emu || !pendingUsb.length) return;
    const accepted = emu.usb_serial(pendingUsb.subarray(0, 4096));
    if (accepted === 0) return;
    pendingUsb = pendingUsb.slice(accepted);
    recordUsb();
  }

  function recordUsb() {
    for (const entry of usbInputs(emu!.drain_usb_recording())) {
      post({ type: "input_applied", epoch: generation, entry });
    }
    updateUsb();
  }

  function drainRtt() {
    if (!emu!.has_rtt()) return;
    if (emu!.has_defmt()) {
      const data = emu!.drain_rtt_string();
      if (data.length) post({ type: "rtt", data, format: "defmt", epoch: generation });
    } else {
      const data = emu!.drain_rtt_bytes();
      if (data.length) post({ type: "rtt", data, format: "raw", epoch: generation }, [data.buffer]);
    }
  }

  function stopScheduling() {
    running = false;
    pacer.reset();
    if (timerId !== null) clearTimeout(timerId);
    timerId = null;
    zeroDelayScheduler.cancel();
  }

  function postPausedState(forceComponents = false) {
    if (!emu) {
      return;
    }
    drainUart();
    drainRtt();
    pollMmioWarnings();
    postBusComponents(forceComponents);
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

  /** Hand over what is waiting for the next slice. */
  function prepareSlice() {
    if (!emu) return;
    // WF-E: offer the pending RX bytes before `run_slice`, so the slice
    // we are about to execute is the one that clocks them in. The
    // emulator spaces the arrivals one frame time apart at the
    // firmware-programmed baud — the cadence is no longer a function of
    // `batchSize` (UI-7's one-byte-per-iteration throttle made it one).
    drainPendingUartRx();
    drainPendingUsb();
    presses.poll(emu.current_tick());
  }

  /** Publish what a slice did. Returns its ticks, or undefined if the run has ended. */
  function finishSlice(tickAfter = emu?.current_tick()): number | undefined {
    if (!emu || tickAfter === undefined) return;
    if (display) pollFrame();
    pollMmioWarnings();
    const sliceHalted = emu.is_halted();
    const sliceLedOn = emu.led_on();
    const sliceLedRgb = readLedRgb();

    const wallAfter = performance.now();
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
      presses.flush();
      drainUart();
      drainRtt();
      postBusComponents();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        ...readIndicators(),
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
      return undefined;
    }

    // Stop on halt
    if (sliceHalted) {
      running = false;
      presses.flush();
      drainUart();
      drainRtt();
      postBusComponents();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        ...readIndicators(),
        halted: true,
        haltReason: emu.halt_reason(),
        running: false,
        speed,
        targetSpeed,
        gpio: readGpioSnapshot(),
      });
      // UI-5: halt snapshot for post-mortem inspection.
      if (debugSnapshotSubscribed) emitDebugSnapshotNow();
      return undefined;
    }

    // Post state + drain UART at ~20Hz (every 50ms), or immediately on speed update
    const wallSinceLastState = wallAfter - lastStateWallTime;
    if (wallSinceLastState >= STATE_INTERVAL_MS || speed !== undefined) {
      drainUart();
      drainRtt();
      postBusComponents();
      post({
        type: "state",
        tick: tickAfter,
        ledOn: sliceLedOn,
        ledRgb: sliceLedRgb,
        ...readIndicators(),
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
    return ticksExecuted;
  }

  function runIteration() {
    if (!emu || !running) return;
    prepareSlice();
    const wallBefore = performance.now();
    // Bound the first slice and adapt to ~8 ms even in unlimited mode.
    const ticks = interactive ? Math.min(batchSize, 8_000) : batchSize;
    const ticksExecuted = finishSlice(emu.run_slice(ticks));
    if (ticksExecuted === undefined) return;
    const wallAfter = performance.now();
    const next = pacer.next(wallBefore, wallAfter, {
      ticksExecuted,
      sysClkHz: cachedSysClkHz,
      targetSpeed,
      currentBatchSize: batchSize,
    });
    batchSize = interactive
      ? Math.min(next.batchSize, Math.max(1000, Math.floor(ticks * 8 / Math.max(0.1, wallAfter - wallBefore))))
      : next.batchSize;
    // Use MessageChannel for unlimited mode zero-delay scheduling
    // to bypass the browser's ~4ms setTimeout(0) clamp.
    if (next.sleepMs === 0 && (targetSpeed === "unlimited" || interactive)) {
      zeroDelayScheduler.schedule(runIteration);
    } else {
      timerId = setTimeout(runIteration, next.sleepMs);
    }
  }

  function applyInput(action: BoardInputAction) {
    const appliedTick = emu!.current_tick();
    if (action.kind === "gpio") emu!.drive_gpio(action.pin, action.level === "high" ? 1 : action.level === "low" ? 0 : -1);
    else if (action.kind === "ethernet") emu!.set_ethernet_cable!(action.plugged);
    else if (action.kind === "spi") {
      if (!firmwareLoaded || !emu?.spi_transfer) throw new Error("SPI input unavailable");
      emu.spi_transfer(JSON.stringify(action.transfer));
    }
    else if (action.kind === "i2c") {
      if (!firmwareLoaded || !emu?.i2c_transfer) throw new Error("I2C input unavailable");
      emu.i2c_transfer(JSON.stringify(action.transfer));
    }
    else if (action.kind === "adc") emu!.set_adc_millivolts(action.channel, action.millivolts);
    else if (action.kind === "button") emu!.set_button(action.name, action.pressed);
    else emu!.board_reset();
    post({ type: "input_applied", epoch: generation, entry: { tick: appliedTick, action } });
  }

  /** Loading replaces the board, so the wiring made before it is connected again. */
  function applyIdleInputs() {
    for (const action of idleInputs.values()) applyInput(action);
  }

  function loadElf(data: Uint8Array, name?: string, candidate?: EmulatorBridgeLike, reset = false) {
    scenario.invalidate();
    presses.clear();
    // WF-G: both load_elf and reset count here, before the emulator check.
    generation += 1;
    warningCursor = 0;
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
    emu.drain_rtt_bytes();
    // UI-8 follow-up: pre-clear pending RX unconditionally. The
    // Rust bridge (`EmulatorBridge::load_elf`) re-creates the
    // board BEFORE parsing the firmware, so even a parse failure
    // leaves the emulator state blank-reset — any queued bytes
    // were addressed to the previous firmware and must never leak
    // into the freshly booted (or blank) one. This matches the
    // stale-input leak guard UI-7 established.
    clearPendingUartRx();
    try {
      if (candidate) {
        scenario.detach();
        emu.free();
        emu = candidate;
        post({type:"project_loaded"});
        // A project brings its own wiring, which may use the same pins.
        idleInputs.clear();
      } else emu.load_elf(data);
      firmwareLoaded = true;
      lastGoodElf = new Uint8Array(data);
      lastGoodElfName = name ?? lastGoodElfName ?? "firmware.elf";
      post({ type: "recording", epoch: generation, state: "fresh" });
      if (reset && usbCable) {
        emu.usb_cable(true);
        recordUsb();
      } else updateUsb();
      applyIdleInputs();
      idleInputs.clear();
      post({
        type: "load_done",
        rtt: emu.is_rp2040() ? emu.has_rtt() : null,
      });
      postBootConfig();
      postBusComponents(true);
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
      firmwareLoaded = false;
      postBootConfig();
      post({ type: "recording", epoch: generation, state: "invalid", reason: "firmware load failed" });
      updateUsb();
      applyIdleInputs();
      post({ type: "error", message: String(e) });
    }
  }

  function startRun() {
    if (!emu || running) return false;
    running = true;
    batchSize = DEFAULT_BATCH_SIZE;
    const now = performance.now();
    lastSpeedWallTime = now;
    lastStateWallTime = now;
    lastSpeedTick = emu.current_tick();
    lastIterationTick = lastSpeedTick;
    return true;
  }

  function pauseRun() {
    stopScheduling();
    presses.flush();
    postPausedState();
  }

  function step(run: () => void) {
    if (!emu) {
      post({ type: "error", message: "emulator not initialized" });
      return;
    }
    // WF-E: a paste buffered while the emulator was paused is put on
    // the wire here; single-stepping then advances virtual time
    // towards the arrival ticks the emulator assigned.
    drainPendingUartRx();
    run();
    pollMmioWarnings();
    emu.poll_rtt();
    drainUart();
    drainRtt();
    post({ type: "step_done", ...readState() });
    // UI-5: single-step advances one instruction — the drawer wants
    // the freshest register view without waiting for the interval.
    if (debugSnapshotSubscribed) emitDebugSnapshotNow();
  }

  let inputCapabilities: ReturnType<typeof parseInputCapabilities> | null = null;
  function handle(cmd: WorkerCommand) {
    if (scenario.gate(cmd)) return;
    switch (cmd.type) {
      case "scenario_run":
      case "scenario_stop":
      case "scenario_compile":
      case "scenario_types":
        scenario.handle(cmd);
        break;
      case "init": {
        usbCable = false;
        lastUsb = undefined;
        inputCapabilities = null;
        try {
          board = cmd.board;
          emu = createEmulator(cmd.board);
          lastGoodElf = null;
          lastGoodElfName = null;
          presses.clear();
          idleInputs.clear();
          firmwareLoaded = false;
          // WF-D: resolve the board's UART port list before anything can
          // drain. Only reached when construction succeeded, so a bogus
          // board id never installs a port list.
          uartPorts = uartPortsForBoard(cmd.board);
          cachedSysClkHz = emu.sys_clk_hz();
          let inputs = EMPTY_INPUT_CAPABILITIES;
          if (typeof emu.input_capabilities_json === "function") inputs = parseInputCapabilities(emu.input_capabilities_json());
          inputCapabilities = inputs;
          post({ type: "init_done", sysClkHz: cachedSysClkHz, inputs });
          postBootConfig();
          postBusComponents(true);
        } catch (e) {
          post({ type: "error", message: String(e) });
        }
        break;
      }

      case "frame_return":
        inFlight = false;
        spare = cmd.buffer;
        pollFrame();
        break;
      case "prepare_project":
      case "load_project":
        try {
          if (!emu || running) throw Error("Pause before opening a project.");
          if (cmd.type === "prepare_project") {
            staged?.free();
            staged = createEmulator(board);
            staged.set_mmio_policy?.(parseBootConfig(emu.config_json!()).mmio);
            if (bootRomBytes) staged.set_boot_rom!(bootRomBytes);
            if (cmd.fixedSysClock) staged.set_fixed_sys_clock!(true);
            staged.set_components!(cmd.specs.join("\n"));
            parseBootConfig(staged.config_json!());
            post({ type: "project_prepared" });
          } else {
            if (!staged) throw Error("Project wiring was not prepared.");
            staged.load_elf(cmd.data);
            if (cmd.peer) staged.usb_peer!(cmd.peer.spec, cmd.peer.bytes);
            const candidate = staged;
            staged = null;
            loadElf(cmd.data, cmd.name, candidate);
          }
        } catch (error) {
          staged?.free();
          staged = null;
          post({type:"project_failed", message:String(error)});
        }
        break;
      case "load_elf": {
        loadElf(cmd.data, cmd.name);
        break;
      }
      case "copy_uf2": {
        presses.flush();
        try {
          if (!emu?.copy_uf2) throw new Error("the emulator is not ready");
          const program = emu.copy_uf2(cmd.data);
          if (program) {
            lastGoodElf = new Uint8Array(cmd.data);
            lastGoodElfName = cmd.name;
          }
          post({ type: "recording", epoch: generation, state: "invalid", reason: "a UF2 file was copied in BOOTSEL mode" });
          post({ type: "uf2_copied", epoch: generation, firmware: program ? cmd.name : null, rtt: emu.is_rp2040() ? emu.has_rtt() : null });
          updateUsb();
          if (!running) postPausedState();
        } catch (error) {
          post({ type: "error", message: String(error) });
        }
        break;
      }
      case "set_boot_rom":
      case "clear_boot_rom":
      case "set_components":
      case "set_mmio_policy": {
        if (!emu || running || (firmwareLoaded && !lastGoodElf && !(cmd.type === "set_boot_rom" && cmd.forRestore))) {
          const settings = cmd.type === "set_components" ? "components" : "Boot & MMIO settings";
          post({ type: "error", message: running ? `Pause before changing ${settings}.` : `Attach firmware before changing ${settings} after restoring a snapshot.` });
          break;
        }
        try {
          if (cmd.type === "set_boot_rom") { parseRomInfo(JSON.parse(emu.set_boot_rom!(cmd.data))); bootRomBytes = cmd.data.slice(); }
          if (cmd.type === "clear_boot_rom") { emu.clear_boot_rom?.(); bootRomBytes = null; }
          if (cmd.type === "set_components") {
            const specs = cmd.specs.join("\n");
            if (cmd.image) emu.set_components_with_image!(specs, cmd.image);
            else emu.set_components!(specs);
          }
          if (cmd.type === "set_mmio_policy") emu.set_mmio_policy?.(cmd.policy);
          postBootConfig();
          // A ROM for a pending restore is applied by that restore; reloading
          // now would discard the paused session even if the restore fails.
          const forRestore = cmd.type === "set_boot_rom" && !!cmd.forRestore;
          if (firmwareLoaded && lastGoodElf && !forRestore) loadElf(lastGoodElf, lastGoodElfName ?? undefined);
        } catch (error) { post({ type: "error", message: String(error) }); }
        break;
      }
      case "save_state": {
        if (!emu || !firmwareLoaded || running) {
          post({ type: "state_error", requestId: cmd.requestId, message: "Pause a loaded emulator before saving a snapshot." });
          break;
        }
        try {
          post({ type: "state_saved", requestId: cmd.requestId, bytes: emu.save_state(cmd.compressed), tick: emu.current_tick() });
        } catch (error) {
          post({ type: "state_error", requestId: cmd.requestId, message: snapshotError(error) });
        }
        break;
      }
      case "restore_state": {
        scenario.invalidate();
        if (!emu) {
          post({ type: "state_error", message: "Emulator not initialized." });
          break;
        }
        // A failed restore must leave a running session running, so refuse
        // instead of stopping first (the UI's paused check can be stale).
        if (running) {
          post({ type: "state_error", message: "Pause the emulator before loading a snapshot." });
          break;
        }
        // Flush the old session's output under its own epoch first: it stays
        // visible if the restore fails, and the board's TX buffers are part
        // of the saved state, so what is buffered after a restore belongs to
        // the restored session and must not be discarded.
        try {
          if (emu.state_requirements_json && emu.config_json) {
            const requirements = parseStateRequirements(emu.state_requirements_json(cmd.data));
            const config = parseBootConfig(emu.config_json());
            if (requirements.bootRomSha256 && config.bootRom?.sha256 !== requirements.bootRomSha256) {
              post({ type: "state_error", message: `This snapshot was saved with boot ROM ${requirements.bootRomSha256.slice(0, 12)} (${requirements.bootRomKnown ?? "unknown"}). Select that ROM to load it.`, requiredBootRom: { sha256: requirements.bootRomSha256, known: requirements.bootRomKnown } });
              break;
            }
          }
          drainUart();
          drainRtt();
          emu.restore_state(cmd.data);
          presses.clear();
          if (emu.config_json && !parseBootConfig(emu.config_json()).bootRom) bootRomBytes = null;
          generation += 1;
          warningCursor = 0;
          clearPendingUartRx();
          idleInputs.clear();
          firmwareLoaded = true;
          const candidate = cmd.firmware ?? (lastGoodElf ? { name: lastGoodElfName ?? "firmware.elf", bytes: lastGoodElf } : undefined);
          const attached = !!candidate && emu.attach_firmware(candidate.bytes);
          lastGoodElf = attached ? new Uint8Array(candidate.bytes) : null;
          lastGoodElfName = attached ? candidate.name : null;
          post({ type: "recording", epoch: generation, state: "invalid", reason: "restored from a snapshot" });
          post({ type: "host_drives", ethernet: emu.ethernet_cable?.() ?? false, epoch: generation, driven: JSON.parse(emu.host_gpio_drives_json()), analog: JSON.parse(emu.host_adc_inputs_json?.() ?? "{}") });
          post({ type: "state_restored", epoch: generation, tick: emu.current_tick(), firmware: lastGoodElfName, rtt: emu.is_rp2040() ? emu.has_rtt() : null });
          updateUsb();
          postBootConfig();
          postPausedState(true);
        } catch (error) {
          post({ type: "state_error", message: snapshotError(error) });
        }
        break;
      }
      case "take_spi_result":
        post({ type: "spi_result", epoch: generation, result: JSON.parse(emu?.take_spi_result?.() ?? "null") });
        break;
      case "take_i2c_result":
        post({ type: "i2c_result", epoch: generation, result: JSON.parse(emu?.take_i2c_result?.() ?? "null") });
        break;
      case "board_input": {
        if (!emu) {
          post({ type: "warning", epoch: generation, message: "board_input: the emulator is not ready" });
          break;
        }
        const action = cmd.action;
        if (!action || typeof action !== "object" ||
          (action.kind === "gpio" && (!Number.isInteger(action.pin) || action.pin < 0 || action.pin > 127 || !["high", "low", "release"].includes(action.level))) ||
          (action.kind === "adc" && (!Number.isInteger(action.channel) || action.channel < 0 || action.channel > 31 || !Number.isInteger(action.millivolts) || action.millivolts < 0 || action.millivolts > 4294967 || (inputCapabilities !== null && ((inputCapabilities.adcChannels >>> action.channel) & 1) === 0))) ||
          (action.kind === "button" && (typeof action.name !== "string" || typeof action.pressed !== "boolean")) ||
          (action.kind === "ethernet" && (!inputCapabilities?.ethernet || !emu.set_ethernet_cable || typeof action.plugged !== "boolean")) ||
          !["gpio", "button", "reset", "adc", "ethernet", "spi", "i2c"].includes(action.kind)) {
          post({ type: "warning", epoch: generation, message: "board_input: invalid action" });
          break;
        }
        // The RESET button of a board without firmware has nothing to restart.
        if (!firmwareLoaded && action.kind === "reset") break;
        if (running && (action.kind === "button" || action.kind === "gpio")) {
          presses.push(action.kind === "button" ? action.name : `gpio${action.pin}`, action, emu.current_tick());
          break;
        }
        presses.flush();
        try {
          applyInput(action);
          if (!firmwareLoaded) {
            if (action.kind === "gpio") {
              if (action.level === "release") idleInputs.delete(`gpio${action.pin}`);
              else idleInputs.set(`gpio${action.pin}`, action);
            } else if (action.kind === "adc") idleInputs.set(`adc${action.channel}`, action);
            else if (action.kind === "ethernet") idleInputs.set("ethernet", action);
            break;
          }
          if (!running) postPausedState();
        } catch (error) {
          post({ type: "warning", epoch: generation, message: `board_input: ${String(error)}` });
        }
        break;
      }
      case "reset": {
        if (!lastGoodElf) {
          post({ type: "error", message: "No firmware loaded to reset" });
          break;
        }
        loadElf(lastGoodElf, undefined, undefined, true);
        break;
      }

      case "run": {
        if (startRun()) runIteration();
        break;
      }

      case "pause": {
        pauseRun();
        break;
      }

      case "step": {
        step(() => emu!.step_one());
        break;
      }

      case "set_speed": {
        targetSpeed = cmd.target;
        // A slice sized for the old speed could stall the new one for seconds.
        batchSize = Math.min(batchSize, DEFAULT_BATCH_SIZE);
        pacer.reset();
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

      case "usb_peer":
      case "usb_cable":
      case "usb_dtr":
      case "usb_serial": {
        if (!emu || !inputCapabilities?.usb) break;
        try {
          if (cmd.type === "usb_peer") {
            emu.usb_peer!(cmd.spec, new Uint8Array(cmd.bytes));
          } else if (cmd.type === "usb_cable") {
            pendingUsb = new Uint8Array();
            emu.usb_cable(cmd.plugged);
          } else if (cmd.type === "usb_dtr") emu.usb_dtr(cmd.high);
          else {
            const room = UART_RX_QUEUE_MAX_BYTES - pendingUsb.length;
            const added = cmd.data.subarray(0, room);
            const merged = new Uint8Array(pendingUsb.length + added.length);
            merged.set(pendingUsb);
            merged.set(added, pendingUsb.length);
            pendingUsb = merged;
            drainPendingUsb();
            if (added.length < cmd.data.length) post({ type:"warning", epoch:generation,
              message: "USB queue full. Dropped " + (cmd.data.length - added.length) + " bytes." });
          }
          recordUsb();
        } catch (error) {
          post({ type:"warning", epoch:generation, message: String(error) });
        }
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
            epoch: generation,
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
            epoch: generation,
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
            epoch: generation,
            message: `push_uart_rx: port ${cmd.port} not available on this board (has ${uartPorts.join(", ")})`,
          });
          break;
        }
        const port = cmd.port;
        const queued = pendingUartRx.get(port) ?? new Uint8Array(0);
        const remaining = UART_RX_QUEUE_MAX_BYTES - queued.length;
        if (remaining <= 0) {
          post({
            type: "warning",
            epoch: generation,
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
        const merged = new Uint8Array(queued.length + accepted.length);
        merged.set(queued);
        merged.set(accepted, queued.length);
        pendingUartRx.set(port, merged);
        if (accepted.length < cmd.data.length) {
          post({
            type: "warning",
            epoch: generation,
            message: `push_uart_rx: port ${port} queue overflow (${cmd.data.length - accepted.length} B dropped, ${UART_RX_QUEUE_MAX_BYTES} B cap)`,
          });
        }
        break;
      }
    }
  }
  /** What a network of boards uses instead of the run loop here. */
  const member = {
    start: startRun, pause: pauseRun, step, prepareSlice, finishSlice,
    get bridge() { return emu; },
    get running() { return running; },
    get loaded() { return firmwareLoaded; },
  };
  return Object.assign(handle, { member });
}

// --- Worker entry point ---
// Only runs in a real Worker context (not during tests).
if (typeof (globalThis as Record<string, unknown>).WorkerGlobalScope !== "undefined") {
  (async () => {
    const { default: init, EmulatorBridge, NetworkBridge, parse_project } = await import("mimop-wasm");
    await init({ module_or_path: await fetchNewFile(wasmUrl) });

    const handle = createHandler(
      (event, transfer, epoch) => self.postMessage({ ...event, epoch }, { transfer }),
      (board) => new EmulatorBridge(board) as unknown as EmulatorBridgeLike,
      async () => {
        const scenario = await import("mimop-wasm-scenario");
        const scenarioUrl = (
          await import("mimop-wasm-scenario/mimop_wasm_scenario_bg.wasm?url")
        ).default;
        await scenario.default({ module_or_path: await fetchNewFile(scenarioUrl) });
        return {
          create: (board: string) => new scenario.EmulatorBridge(board) as unknown as ScenarioBridgeLike,
          compile: (source: string) =>
            scenario.EmulatorBridge.scenario_compile(source),
          types: scenario.scenario_types,
        };
      },
    );

    self.postMessage({ type: "ready", epoch: 0 });
    let network: ReturnType<typeof createNetworkHandler> | undefined;
    self.onmessage = ({ data }: MessageEvent<WorkerCommand | ReadProject | OpenNetwork | MemberCommand>) => {
      if ("member" in data) return network?.(data.member, data.command);
      if (data.type === "open_network") {
        network = createNetworkHandler(data.network,
          (member, event, transfer, epoch) => self.postMessage({ member, event: { ...event, epoch } }, { transfer }),
          (board) => new EmulatorBridge(board) as unknown as EmulatorBridgeLike,
          () => new NetworkBridge() as unknown as NetworkBridgeLike);
        return;
      }
      if (data.type !== "read_project") return handle(data);
      const answer: ProjectRead = { type: "project_read", id: data.id };
      try {
        answer.json = parse_project(data.source);
      } catch (error) {
        answer.error = String(error);
      }
      self.postMessage(answer);
    };
  })().catch(error => {
    const failed: LoadFailed = { type: "load_failed", message: error instanceof Error ? error.message : String(error) };
    self.postMessage(failed);
  });
}
