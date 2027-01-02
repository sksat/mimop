import type { BusComponentInfo } from "../connected/busComponents";
/** Target emulation speed: a multiplier (e.g. 1.0 = realtime) or "unlimited". */
import type { InputCapabilities, RecordedAction, RecordedInput } from "../recording/types";
import type { BootConfig, LiveBoot, MmioPolicy } from "../boot/bootConfig";
export type BoardInputAction = Extract<RecordedAction, { kind: "gpio" | "button" | "reset" | "adc" | "ethernet" | "spi" | "i2c" }>;
export type SpeedTarget = number | "unlimited";

/** Commands sent from the main thread to the emulator worker. */
export type UsbPeer = { spec: string; bytes: Uint8Array };
export type PeerState = { device: string; address: number; configured: boolean; pending: number; output: number[]; ports: PeerState[] };
export type UsbState = {
  peer?: PeerState;
  cable: boolean;
  status: "detached" | "enumerating" | "ready" | "no_serial" | "malformed" | "stalled";
};
export type UsbCommand =
  | { type: "usb_peer"; spec: string; bytes: number[] }
  | { type: "usb_cable"; plugged: boolean }
  | { type: "usb_serial"; data: Uint8Array }
  | { type: "usb_dtr"; high: boolean };

export type SessionCommand =
  | UsbCommand
  | { type: "prepare_project"; specs: string[]; fixedSysClock?: boolean }
  | { type: "load_project"; peer?: UsbPeer; data: Uint8Array; name: string }
  | { type: "init"; board: string }
  | { type: "load_elf"; data: Uint8Array; name?: string }
  /** Copies a UF2 file to the USB drive of BOOTSEL mode, also while the board runs. */
  | { type: "copy_uf2"; data: Uint8Array; name: string }
  | { type: "save_state"; requestId: number; compressed: boolean }
  | { type: "restore_state"; data: Uint8Array; firmware?: { name: string; bytes: Uint8Array } }
  | { type: "set_boot_rom"; data: Uint8Array; forRestore?: boolean }
  | { type: "clear_boot_rom" }
  | { type: "set_components"; specs: string[]; image?: Uint8Array }
  | { type: "set_mmio_policy"; policy: MmioPolicy }
  | { type: "reset" }
  | { type: "take_spi_result" }
  | { type: "take_i2c_result" }
  | { type: "board_input"; action: BoardInputAction }
  | { type: "scenario_run"; source: string; seed: string; limitTicks?: number }
  | { type: "scenario_stop" }
  | { type: "scenario_compile"; source: string; requestId?: number }
  | { type: "scenario_types" }
  | { type: "run" }
  | { type: "pause" }
  | { type: "step" }
  | { type: "set_speed"; target: SpeedTarget }
  /**
   * UI-5: subscribe to periodic `debug_snapshot` events. The worker
   * throttles emissions to at most one every `intervalMs`
   * (default 250ms → 4 Hz) so the JSON envelope build stays off the
   * hot path even in unlimited speed mode. On subscribe the worker
   * always sends one fresh snapshot immediately.
   *
   * `intervalMs` omitted (or non-positive) → resets to the built-in
   * default (250ms). The worker does NOT preserve the previous
   * subscription's interval across a resubscribe.
   */
  | { type: "subscribe_debug_snapshot"; intervalMs?: number }
  /**
   * UI-5: stop periodic snapshot emissions. Idempotent — a second
   * unsubscribe from an already-idle worker is a no-op.
   */
  | { type: "unsubscribe_debug_snapshot" }
  /**
   * UI-5: request a one-shot snapshot regardless of subscription
   * state. Used by the UI to force-refresh after a manual event.
   *
   * Silent no-op when the emulator has not yet been initialized
   * (differs from `load_elf` / `step`, which post an `error` event
   * on the same precondition). The rationale: `request_debug_snapshot`
   * is a display-refresh nudge, not a state-changing command, and a
   * "no emulator" error would be indistinguishable from a valid
   * empty snapshot on the UI side.
   */
  | { type: "request_debug_snapshot" }
  /**
   * UI-7: inject bytes into a virtual UART's RX FIFO (device sees them
   * as if a host had transmitted). `port` matches the board's
   * `drain_uart_tx` / `push_uart_rx` index (RP2040/RP2350: 0=UART0,
   * 1=UART1; Arduino UNO: 0=USART0, others no-op at the board layer).
   *
   * WF-G: the worker validates `port` twice — first as a shape (finite
   * non-negative u8), then against the board's own `BOARD_UART_PORTS`
   * entry, the same list the TX drain walks. A port outside that list is
   * warned about and dropped here rather than queued for a bridge that
   * can only refuse it. Accepted bytes go into a bounded per-port queue
   * and are handed to the emulator's RX wire a wire-load at a time; the
   * emulator spaces their arrival at the firmware-programmed baud, so
   * the hardware FIFO (PL011: 32 bytes, AVR: 2 bytes) cannot overflow
   * from a bulk paste. `data` is a raw byte buffer — UTF-8 encoding
   * happens on the UI side so this transport stays text-agnostic.
   */
  | { type: "push_uart_rx"; port: number; data: Uint8Array };

/** RGB LED state for boards with multiple LEDs (e.g. XIAO RP2040). */
export interface LedRgb {
  r: boolean;
  g: boolean;
  b: boolean;
}

/**
 * UI-6: GPIO output snapshot piggybacked on `state` / `step_done` events
 * so the BoardRenderer can highlight active pins in real time.
 *
 * Split-word: JS bitwise operators are 32-bit but RP2350 has 48 GPIOs.
 * Consumers pick the right word from the pin's linear MCU number:
 *   const bit = gpio.pinNumber < 32
 *     ? (snap.outputLo >>> gpio.pinNumber) & 1
 *     : ((snap.outputHi ?? 0) >>> (gpio.pinNumber - 32)) & 1;
 *
 * `outputHi` / `outputEnableHi` are elided when `pinCount <= 32` (Pico,
 * XIAO RP2040, Arduino UNO).
 *
 * UI-8 nit (6): the Rust emitter (`Emulator::gpio_snapshot_json`) does
 * NOT populate any `input*` field today, so we deliberately omit
 * `inputLo` / `inputHi` from the TS shape to keep the type honest.
 * The future input-visualisation step must reintroduce these fields
 * together with the Rust emitter change so the TS surface never
 * advertises data the worker cannot produce.
 */
export interface GpioSnapshot {
  /** Bit mask over `InputCapabilities.pinFunctions[pin]` for each pin. */
  functions?: number[];
  ws2812?: number[];
  /** As `ws2812`, for the LEDs on the board itself. */
  pixels?: number[];
  padLo?: number;
  padHi?: number;
  padUpper?: number[];
  upper?: number[];
  upperEnable?: number[];
  pinCount: number;
  outputLo: number;
  outputHi?: number;
  outputEnableLo: number;
  outputEnableHi?: number;
}

/** Events sent from the emulator worker back to the main thread. */
export type EventPayload =
  | { type: "project_prepared" }
  | { type: "project_loaded" }
  | { type: "project_failed"; message: string }
  | { type: "frame"; epoch: number; width: number; height: number; flags: number; buffer: ArrayBuffer }
  | { type: "ready" }
  | { type: "scenario_started"; epoch: number }
  | { type: "scenario_progress"; epoch: number; tick: number }
  | {
      type: "scenario_done";
      epoch: number;
      passed: boolean;
      tick: number;
      outcome: unknown;
      text: string;
      log: unknown[];
    }
  | { type: "scenario_compile_error"; epoch: number; diagnostics: unknown[] }
  | { type: "scenario_stopped"; epoch: number; tick: number }
  | {
      type: "scenario_compiled";
      epoch: number;
      requestId?: number;
      diagnostics: unknown[];
    }
  | { type: "scenario_types"; epoch: number; dts: string }
  | { type: "scenario_error"; epoch: number; message: string }
  | { type: "scenario_fatal"; message: string }
  | { type: "init_done"; sysClkHz: number; inputs: InputCapabilities }
  | { type: "bus_components"; epoch: number; supported: boolean; componentStatus: BusComponentInfo[] }
  | { type: "boot_config"; epoch?: number; config: BootConfig; live: LiveBoot }
  | { type: "mmio_warnings"; epoch: number; start: number; warnings: string[] }
  | { type: "spi_result"; epoch: number; result: { bus: number; words: (number | null)[] } | null }
  | { type: "i2c_result"; epoch: number; result: { bus: number; acks: boolean[]; bytes: number[] } | null }
  | { type: "input_applied"; epoch: number; entry: RecordedInput }
  | { type: "usb_state"; epoch: number; usb: UsbState }
  | { type: "usb_tx"; epoch: number; data: Uint8Array }
  | { type: "ethernet_frames"; epoch: number; bytes: Uint8Array }
  | { type: "host_drives"; ethernet: boolean; epoch: number; driven: Record<number, "high" | "low">; analog: Record<number, number> }
  | { type: "recording"; epoch: number; state: "fresh" }
  | { type: "recording"; epoch: number; state: "invalid"; reason: string }
  /**
   * Successful load. `rtt` is true when the ELF contains an RTT control
   * block, false when it does not, and null when the board cannot read
   * RTT at all (the bridge's `is_rp2040()`, i.e. `Board::has_rtt`),
   * so the UI never describes RTT for a board that has none.
   */
  | { type: "load_done"; rtt: boolean | null }
  /** The board restarted. `firmware` names the file if it has a program; otherwise it only changed data. */
  | { type: "uf2_copied"; epoch: number; firmware: string | null; rtt: boolean | null }
  | { type: "state_saved"; requestId: number; bytes: Uint8Array; tick: number }
  | { type: "state_error"; requestId?: number; message: string; requiredBootRom?: { sha256: string; known: string | null } }
  | { type: "state_restored"; epoch: number; tick: number; firmware: string | null; rtt: boolean | null }
  | { type: "error"; message: string }
  | { type: "warning"; message: string; epoch: number }
  | {
      type: "state";
      usb?: UsbState;
      tick: number;
      ledOn: boolean | undefined;
      ledRgb?: LedRgb;
      ledMask?: number;
      linkMbps?: number;
      halted: boolean;
      haltReason: string | undefined;
      bootDrive?: string | null;
      /** Pins that stop the chip, such as `run`, and that are low. */
      heldPins?: string[];
      running: boolean;
      speed: number | undefined;
      targetSpeed: SpeedTarget;
      /** UI-6: GPIO output snapshot (addition-only; optional for backcompat). */
      gpio?: GpioSnapshot;
    }
  /**
   * WF-D: UART TX output, tagged with the port it came from.
   *
   * `port` is required, mirroring `push_uart_rx` on the command side —
   * TX and RX describe the same physical UART and must agree on how it
   * is named. An optional `port` defaulting to 0 would let a producer
   * that forgot to tag its event silently dump UART1's output into the
   * UART0 pane, and nothing downstream could tell that apart from
   * genuine UART0 traffic.
   *
   * Valid values are the board's entry in `BOARD_UART_PORTS`; the
   * worker only ever emits ports from that table.
   *
   * The session generation separates output drained before and after reload.
   */
  | { type: "uart"; port: number; data: Uint8Array; epoch: number }
  /** Same `epoch` as `uart`: RTT drained before a load/reset is stale. */
  | { type: "rtt"; data: string; format: "defmt"; epoch: number }
  | { type: "rtt"; data: Uint8Array; format: "raw"; epoch: number }
  | {
      type: "step_done";
      tick: number;
      ledOn: boolean | undefined;
      ledRgb?: LedRgb;
      ledMask?: number;
      linkMbps?: number;
      halted: boolean;
      haltReason: string | undefined;
      bootDrive?: string | null;
      /** Pins that stop the chip, such as `run`, and that are low. */
      heldPins?: string[];
      /** UI-6: GPIO output snapshot (addition-only; optional for backcompat). */
      gpio?: GpioSnapshot;
    }
  /**
   * UI-5: integrated debug snapshot envelope. `data` is the JSON
   * string produced by the Rust `Board::snapshot_all_json` — the
   * frontend parses lazily so a bogus tick doesn't crash the worker
   * pipeline. See `DebugSnapshotEnvelope` for the schema.
   */
  | { type: "debug_snapshot"; tick: number; data: string };

/**
 * UI-5: integrated debug snapshot envelope (schema_version = 1).
 *
 * Mirrors the JSON produced by `mimop::board::Board::snapshot_all_json`.
 * Optional sections use the trait's default `{}` payload; consumers must
 * treat every nested field as potentially missing so future SoCs (or a
 * board without DMA/PIO) can degrade gracefully.
 */
export interface DebugSnapshotEnvelope {
  schema_version: 1;
  board: string;
  tick: number;
  profile: Record<string, number>;
  dma: {
    channels?: Array<{
      read_addr: number;
      write_addr: number;
      trans_count: number;
      ctrl: number;
      busy: boolean;
      en: boolean;
      remaining: number;
    }>;
    intr?: number;
    ints?: number[];
  };
  pio: {
    blocks?: Array<{
      ctrl: number;
      fstat: number;
      flevel: number;
      intr: number;
      ints0: number;
      ints1: number;
      gpio_out: number;
      gpio_oe: number;
      sms: Array<{
        pc: number;
        clkdiv: number;
        execctrl: number;
        shiftctrl: number;
        pinctrl: number;
        enabled: boolean;
        tx_level: number;
        rx_level: number;
      }>;
    }>;
  };
  cpu: {
    arch_name: string;
    pc_byte_addr: number;
    registers: Array<{
      name: string;
      value: number;
      /**
       * UI-8 nit (5): adding new bit widths (e.g. 64 for RV64 / AArch64)
       * requires bumping `schema_version` — the renderer's hex-digit
       * padding derives from this field, so a wider register would
       * silently truncate the display without a matched frontend
       * update. Keep the union closed until the envelope version
       * gains a bump.
       */
      bit_width: 8 | 16 | 32;
    }>;
  };
  // Rust 側は常に emit する (default で {})、TS 側は required。
  capabilities: {
    dma_channels?: number;
    pio_blocks?: number;
    pio_sms_per_block?: number;
  };
}
