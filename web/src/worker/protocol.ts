/** Target emulation speed: a multiplier (e.g. 1.0 = realtime) or "unlimited". */
export type SpeedTarget = number | "unlimited";

/** Commands sent from the main thread to the emulator worker. */
export type WorkerCommand =
  | { type: "init"; board: string }
  | { type: "load_elf"; data: Uint8Array }
  | { type: "run" }
  | { type: "pause" }
  | { type: "step" }
  | { type: "set_speed"; target: SpeedTarget };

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
    };
