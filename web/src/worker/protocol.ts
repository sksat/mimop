/** Target emulation speed: a multiplier (e.g. 1.0 = realtime) or "unlimited". */
export type SpeedTarget = number | "unlimited";

/** Commands sent from the main thread to the emulator worker. */
export type WorkerCommand =
  | { type: "init"; board: string }
  | { type: "load_elf"; data: Uint8Array }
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
   */
  | { type: "request_debug_snapshot" };

/** RGB LED state for boards with multiple LEDs (e.g. XIAO RP2040). */
export interface LedRgb {
  r: boolean;
  g: boolean;
  b: boolean;
}

/** Events sent from the emulator worker back to the main thread. */
export type WorkerEvent =
  | { type: "ready" }
  | { type: "init_done"; sysClkHz: number }
  | { type: "load_done" }
  | { type: "error"; message: string }
  | { type: "warning"; message: string }
  | {
      type: "state";
      tick: number;
      ledOn: boolean | undefined;
      ledRgb?: LedRgb;
      halted: boolean;
      haltReason: string | undefined;
      running: boolean;
      speed: number | undefined;
      targetSpeed: SpeedTarget;
    }
  | { type: "uart"; data: string }
  | { type: "rtt"; data: string; format: "defmt" | "raw" }
  | {
      type: "step_done";
      tick: number;
      ledOn: boolean | undefined;
      ledRgb?: LedRgb;
      halted: boolean;
      haltReason: string | undefined;
    }
  /**
   * UI-5: integrated debug snapshot envelope. `data` is the JSON
   * string produced by the Rust `BoardSystem::snapshot_all_json` — the
   * frontend parses lazily so a bogus tick doesn't crash the worker
   * pipeline. See `DebugSnapshotEnvelope` for the schema.
   */
  | { type: "debug_snapshot"; tick: number; data: string };

/**
 * UI-5: integrated debug snapshot envelope (schema_version = 1).
 *
 * Mirrors the JSON produced by `essiun_core::board::BoardSystem::snapshot_all_json`.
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
