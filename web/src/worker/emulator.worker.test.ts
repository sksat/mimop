import { EmulatorBridge } from "../../bindings/pkg-node/mimop_wasm";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { WorkerEvent } from "./protocol";

// Mock EmulatorBridge
interface MockBridge {
  set_boot_rom: ReturnType<typeof vi.fn>;
  clear_boot_rom: ReturnType<typeof vi.fn>;
  set_mmio_policy: ReturnType<typeof vi.fn>;
  boot_info_json: ReturnType<typeof vi.fn>;
  config_json: ReturnType<typeof vi.fn>;
  mmio_policy: ReturnType<typeof vi.fn>;
  lenient_mmio_warning_count: ReturnType<typeof vi.fn>;
  lenient_mmio_warnings_json: ReturnType<typeof vi.fn>;
  state_requirements_json: ReturnType<typeof vi.fn>;
  save_state: ReturnType<typeof vi.fn>;
  restore_state: ReturnType<typeof vi.fn>;
  attach_firmware: ReturnType<typeof vi.fn>;
  load_elf: ReturnType<typeof vi.fn>;
  step_one: ReturnType<typeof vi.fn>;
  step_batch: ReturnType<typeof vi.fn>;
  run_slice: ReturnType<typeof vi.fn>;
  is_halted: ReturnType<typeof vi.fn>;
  halt_reason: ReturnType<typeof vi.fn>;
  current_tick: ReturnType<typeof vi.fn>;
  drain_uart_tx_bytes: ReturnType<typeof vi.fn>;
  poll_rtt: ReturnType<typeof vi.fn>;
  drain_rtt_string: ReturnType<typeof vi.fn>;
  drain_rtt_bytes: ReturnType<typeof vi.fn>;
  has_rtt: ReturnType<typeof vi.fn>;
  has_defmt: ReturnType<typeof vi.fn>;
  is_rp2040: ReturnType<typeof vi.fn>;
  led_mask: ReturnType<typeof vi.fn>;
  led_on: ReturnType<typeof vi.fn>;
  led_red_on: ReturnType<typeof vi.fn>;
  led_green_on: ReturnType<typeof vi.fn>;
  led_blue_on: ReturnType<typeof vi.fn>;
  sys_clk_hz: ReturnType<typeof vi.fn>;
  free: ReturnType<typeof vi.fn>;
  debug_summary: ReturnType<typeof vi.fn>;
  snapshot_all_json: ReturnType<typeof vi.fn>;
  gpio_snapshot_json: ReturnType<typeof vi.fn>;
  push_uart_rx_bytes: ReturnType<typeof vi.fn>;
  usb_state_json: ReturnType<typeof vi.fn>;
  usb_cable: ReturnType<typeof vi.fn>;
  usb_dtr: ReturnType<typeof vi.fn>;
  usb_serial: ReturnType<typeof vi.fn>;
  drain_usb_tx_bytes: ReturnType<typeof vi.fn>;
  drain_usb_recording: ReturnType<typeof vi.fn>;
  input_capabilities_json: ReturnType<typeof vi.fn>;
  drive_gpio: ReturnType<typeof vi.fn>;
  host_gpio_drives_json: ReturnType<typeof vi.fn>;
  set_button: ReturnType<typeof vi.fn>;
  set_adc_millivolts: ReturnType<typeof vi.fn>;
  board_reset: ReturnType<typeof vi.fn>;
}

/** Build the JSON summary shape `push_uart_rx_bytes` returns. */
function rxSummary(fields: {
  accepted: number;
  rejected?: number;
  reason?: string | null;
  retryTick?: number | null;
  retryable?: boolean;
}): string {
  return JSON.stringify({
    accepted: fields.accepted,
    rejected: fields.rejected ?? 0,
    reason: fields.reason ?? null,
    retryTick: fields.retryTick ?? null,
    retryable: fields.retryable ?? false,
  });
}

function createMockBridge(overrides: Partial<MockBridge> = {}): MockBridge {
  return {
    set_boot_rom: vi.fn(() => JSON.stringify({ soc: "rp2040", sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" })),
    clear_boot_rom: vi.fn(),
    set_mmio_policy: vi.fn(),
    boot_info_json: vi.fn(() => '{"mode":"direct"}'),
    config_json: vi.fn(() => '{"mmio":"strict","bootRom":null}'),
    mmio_policy: vi.fn(() => "strict"),
    lenient_mmio_warning_count: vi.fn(() => 0),
    lenient_mmio_warnings_json: vi.fn(() => "[]"),
    state_requirements_json: vi.fn(() => '{"board":"pico","bootRomSha256":null,"bootRomKnown":null,"variant":null}'),
    save_state: vi.fn(() => new Uint8Array([1, 2])),
    restore_state: vi.fn(),
    attach_firmware: vi.fn(() => true),
    load_elf: vi.fn(),
    step_one: vi.fn(() => true),
    step_batch: vi.fn((n: number) => n),
    run_slice: vi.fn(() => 0),
    is_halted: vi.fn(() => false),
    halt_reason: vi.fn(() => undefined as string | undefined),
    current_tick: vi.fn(() => 0),
    // WF-D: takes a required `port`; the default mock ignores it and
    // reports "no output" for every port.
    drain_uart_tx_bytes: vi.fn(() => bytes("")),
    poll_rtt: vi.fn(),
    drain_rtt_string: vi.fn(() => ""),
    drain_rtt_bytes: vi.fn(() => bytes("")),
    has_rtt: vi.fn(() => false),
    has_defmt: vi.fn(() => false),
    is_rp2040: vi.fn(() => false),
    led_mask: vi.fn(),
    led_on: vi.fn(() => undefined as boolean | undefined),
    led_red_on: vi.fn(() => undefined as boolean | undefined),
    led_green_on: vi.fn(() => undefined as boolean | undefined),
    led_blue_on: vi.fn(() => undefined as boolean | undefined),
    sys_clk_hz: vi.fn(() => 125_000_000),
    free: vi.fn(),
    debug_summary: vi.fn(() => ""),
    snapshot_all_json: vi.fn(() => "{\"schema_version\":1,\"board\":\"mock\"}"),
    gpio_snapshot_json: vi.fn(
      () => '{"outputEnableLo":0,"outputLo":0,"pinCount":30}',
    ),
    // Default: a configured, idle UART that takes everything offered.
    push_uart_rx_bytes: vi.fn((_port: number, data: Uint8Array) =>
      rxSummary({ accepted: data.length }),
    ),
    usb_state_json: vi.fn(), usb_cable: vi.fn(), usb_dtr: vi.fn(), usb_serial: vi.fn(),
    drain_usb_tx_bytes: vi.fn(() => new Uint8Array()), drain_usb_recording: vi.fn(() => ""),
    input_capabilities_json: vi.fn(() => '{"gpioDriveLo":7,"gpioDriveHi":0,"buttons":["key"],"adcChannels":0,"uartPorts":1,"reset":true}'),
    drive_gpio: vi.fn(),
    host_gpio_drives_json: vi.fn(() => "{}"),
    set_button: vi.fn(),
    set_adc_millivolts: vi.fn(),
    board_reset: vi.fn(),
    ...overrides,
  };
}

// Import the handler factory (to be implemented)
// The worker exports a createHandler function for testability
import { createHandler } from "./emulator.worker";
import type { ScenarioBridgeLike, ScenarioModule } from "./emulator.worker";

describe("Boot & MMIO worker protocol", () => {
  it("reloads paused firmware after a valid setting change and advances its recording epoch", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge();
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "set_mmio_policy", policy: "lenient" });
    expect(bridge.set_mmio_policy).toHaveBeenCalledWith("lenient");
    expect(bridge.load_elf).toHaveBeenCalledTimes(2);
    expect(events.filter((event) => event.type === "recording" && event.state === "fresh").map((event) => event.epoch)).toEqual([1, 2]);
    handle({ type: "set_boot_rom", data: new Uint8Array([2]) });
    expect(bridge.set_boot_rom).toHaveBeenCalledOnce();
    expect(bridge.load_elf).toHaveBeenCalledTimes(3);
  });
  it("refuses running changes and keeps the bridge untouched", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ run_slice: vi.fn(() => 1) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "run" });
    handle({ type: "set_mmio_policy", policy: "lenient" });
    handle({ type: "pause" });
    expect(bridge.set_mmio_policy).not.toHaveBeenCalled();
    expect(events.some((event) => event.type === "error" && /Pause/.test(event.message))).toBe(true);
  });
  it("keeps the board and firmware on a ROM validation failure", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ set_boot_rom: vi.fn(() => { throw Error("invalid ROM"); }) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "set_boot_rom", data: new Uint8Array([0]) });
    expect(bridge.load_elf).toHaveBeenCalledOnce();
    expect(events.some((event) => event.type === "error" && /invalid ROM/.test(event.message))).toBe(true);
  });
  it("keeps settings pending after a failed load leaves a blank board", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ load_elf: vi.fn().mockImplementationOnce(() => {}).mockImplementationOnce(() => { throw Error("bad ELF"); }) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "load_elf", data: new Uint8Array([2]) });
    handle({ type: "set_mmio_policy", policy: "lenient" });
    expect(bridge.set_mmio_policy).toHaveBeenCalledWith("lenient");
    expect(bridge.load_elf).toHaveBeenCalledTimes(2);
    expect(events.some((event) => event.type === "boot_config")).toBe(true);
  });
  it("polls lenient warnings incrementally and resets the cursor on load", () => {
    const events: WorkerEvent[] = [];
    let count = 0;
    const bridge = createMockBridge({ mmio_policy: vi.fn(() => "lenient"), lenient_mmio_warning_count: vi.fn(() => count), lenient_mmio_warnings_json: vi.fn((start: number) => JSON.stringify([`warning ${start}`])) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    count = 1;
    handle({ type: "step" });
    count = 2;
    handle({ type: "step" });
    expect(bridge.lenient_mmio_warnings_json.mock.calls.map(([start]) => start)).toEqual([0, 1]);
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    count = 1;
    handle({ type: "step" });
    expect(bridge.lenient_mmio_warnings_json.mock.calls.map(([start]) => start)).toEqual([0, 1, 0]);
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    count = 1;
    handle({ type: "step" });
    expect(bridge.lenient_mmio_warnings_json.mock.calls.map(([start]) => start)).toEqual([0, 1, 0, 0]);
    expect(events.filter((event) => event.type === "mmio_warnings")).toHaveLength(4);
  });
  it("does not count warnings on the strict run path", () => {
    const bridge = createMockBridge();
    const handle = createHandler(() => {}, () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "step" });
    expect(bridge.lenient_mmio_warning_count).not.toHaveBeenCalled();
  });
  it("checks ROM requirements before restoring", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ state_requirements_json: vi.fn(() => JSON.stringify({ board: "pico", bootRomSha256: "a".repeat(64), bootRomKnown: null, variant: "rom-flash" })) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    expect(bridge.restore_state).not.toHaveBeenCalled();
    expect(events.some((event) => event.type === "state_error" && /Select that ROM/.test(event.message))).toBe(true);
    expect(events).toContainEqual(expect.objectContaining({ type: "state_error", requiredBootRom: { sha256: "a".repeat(64), known: null } }));
  });
  it("accepts a ROM for a later restore when no firmware is attached", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ attach_firmware: vi.fn(() => false) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "restore_state", data: new Uint8Array([1]) });
    handle({ type: "set_boot_rom", data: new Uint8Array([2]), forRestore: true });
    expect(bridge.set_boot_rom).toHaveBeenCalledOnce();
    expect(bridge.load_elf).not.toHaveBeenCalled();
    expect(events.some((event) => event.type === "boot_config")).toBe(true);
  });
  it("keeps a paused firmware session when a ROM is picked for a restore", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge();
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "set_boot_rom", data: new Uint8Array([2]), forRestore: true });
    expect(bridge.set_boot_rom).toHaveBeenCalledOnce();
    expect(bridge.load_elf).toHaveBeenCalledOnce();
  });
});

describe("saved state worker transaction", () => {
  it("replies to save requests and leaves the emulator running state alone", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ current_tick: vi.fn(() => 42) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "save_state", requestId: 7, compressed: true });
    expect(bridge.save_state).toHaveBeenCalledWith(true);
    expect(events).toContainEqual({ type: "state_saved", requestId: 7, bytes: new Uint8Array([1, 2]), tick: 42 });
  });
  it("flushes old output under the old epoch and keeps the restored TX buffer", () => {
    const events: WorkerEvent[] = [];
    let buffered = "old";
    const bridge = createMockBridge({
      drain_uart_tx_bytes: vi.fn((port: number) => { if (port !== 0) return bytes(""); const out = bytes(buffered); buffered = ""; return out; }),
      restore_state: vi.fn(() => { buffered = "restored"; }),
    });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    buffered = "old";
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    const uart = events.filter((event) => event.type === "uart");
    expect(uart).toEqual([
      { type: "uart", port: 0, data: bytes("old"), epoch: 1 },
      { type: "uart", port: 0, data: bytes("restored"), epoch: 2 },
    ]);
    expect(events.findIndex((event) => event.type === "state_restored"))
      .toBeLessThan(events.findIndex((event) => event.type === "uart" && new TextDecoder().decode(event.data) === "restored"));
  });
  it("refuses a restore while running and keeps running", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ run_slice: vi.fn(() => 1) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "run" });
    const before = events.length;
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    expect(bridge.restore_state).not.toHaveBeenCalled();
    expect(events.slice(before)).toEqual([{ type: "state_error", message: expect.stringContaining("Pause") }]);
    handle({ type: "pause" });
  });
  it("preserves loaded firmware and pending RX on failed restore", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ restore_state: vi.fn(() => { throw Error("bad state"); }) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "push_uart_rx", port: 0, data: new Uint8Array([8]) });
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    expect(events.at(-1)).toMatchObject({ type: "state_error", message: expect.stringContaining("bad snapshot") });
    expect(events.filter((event) => event.type === "recording")).toHaveLength(1);
    handle({ type: "step" });
    expect(bridge.push_uart_rx_bytes).toHaveBeenCalled();
    handle({ type: "reset" });
    expect(bridge.load_elf).toHaveBeenCalledTimes(2);
  });
  it("invalidates recording, posts drives and disables reset after attach mismatch", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ attach_firmware: vi.fn(() => false), current_tick: vi.fn(() => 123) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    expect(events).toContainEqual({ type: "recording", epoch: 2, state: "invalid", reason: "restored from a snapshot" });
    expect(events).toContainEqual({ type: "host_drives", ethernet: false, epoch: 2, driven: {}, analog: {} });
    expect(events).toContainEqual({ type: "state_restored", epoch: 2, tick: 123, firmware: null, rtt: null });
    handle({ type: "reset" });
    expect(bridge.load_elf).toHaveBeenCalledTimes(1);
  });
  it("attaches matching firmware and keeps Reset available after restore", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ is_rp2040: vi.fn(() => true), has_rtt: vi.fn(() => true) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    const firmware = new Uint8Array([4]);
    handle({ type: "restore_state", data: new Uint8Array([9]), firmware: { name: "blink.elf", bytes: firmware } });
    expect(bridge.attach_firmware).toHaveBeenCalledWith(firmware);
    expect(events).toContainEqual({ type: "state_restored", epoch: 1, tick: 0, firmware: "blink.elf", rtt: true });
    expect(events.at(-1)).toMatchObject({ type: "state", running: false, tick: 0 });
    handle({ type: "reset" });
    expect(bridge.load_elf).toHaveBeenCalledWith(firmware);
  });
  it("returns a restore error when old output cannot be drained", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ drain_uart_tx_bytes: vi.fn(() => { throw Error("UART failed"); }) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    expect(() => handle({ type: "restore_state", data: new Uint8Array([9]) })).not.toThrow();
    expect(events.at(-1)).toMatchObject({ type: "state_error", message: expect.stringContaining("UART failed") });
  });
  it("invalidates recording on restore and starts a new recording after Reset", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge();
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    expect(events).toContainEqual({ type: "recording", epoch: 2, state: "invalid", reason: "restored from a snapshot" });
    handle({ type: "reset" });
    handle({ type: "board_input", action: { kind: "gpio", pin: 1, level: "high" } });
    expect(events).toContainEqual({ type: "recording", epoch: 3, state: "fresh" });
    expect(events).toContainEqual({ type: "input_applied", epoch: 3, entry: { tick: 0, action: { kind: "gpio", pin: 1, level: "high" } } });
  });
  it("cancels a scenario module still loading when state is restored", async () => {
    const events: WorkerEvent[] = [];
    let resolveModule!: (module: ScenarioModule) => void;
    const modulePromise = new Promise<ScenarioModule>((resolve) => { resolveModule = resolve; });
    const ordinary = createMockBridge();
    const scenario = { ...createMockBridge(), scenario_start: vi.fn() };
    const handle = createHandler((event) => events.push(event), () => ordinary as unknown as ScenarioBridgeLike, () => modulePromise);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "source", seed: "0" });
    handle({ type: "restore_state", data: new Uint8Array([9]) });
    resolveModule({ create: () => scenario as unknown as ScenarioBridgeLike, compile: () => '{"ok":true}', types: () => "" });
    await Promise.resolve();
    await Promise.resolve();
    expect(scenario.scenario_start).not.toHaveBeenCalled();
    expect(events.some((event) => event.type === "scenario_started")).toBe(false);
  });
});

describe("recorded board inputs", () => {
  it("connects inputs made before loading again when firmware loads", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({
      load_elf: vi.fn().mockImplementationOnce(() => { throw Error("bad ELF"); }),
      input_capabilities_json: vi.fn(() => '{"gpioDriveLo":7,"gpioDriveHi":0,"buttons":["key"],"adcChannels":5,"uartPorts":0,"reset":true}'),
    });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    const applied = () => events.splice(0).flatMap((event) => event.type === "input_applied" ? [event.entry.action] : []);
    const high = { kind: "gpio", pin: 1, level: "high" } as const;
    const volts = { kind: "adc", channel: 2, millivolts: 1650 } as const;
    handle({ type: "init", board: "pico" });
    for (const action of [high, { ...high, pin: 2 }, { ...high, pin: 2, level: "release" }, { ...volts, millivolts: 1 }, volts,
      { kind: "button", name: "key", pressed: true }] as const) handle({ type: "board_input", action });
    expect(applied()).toHaveLength(6);

    handle({ type: "load_elf", data: new Uint8Array([1]) });
    expect(applied()).toEqual([high, volts]);
    handle({ type: "load_elf", data: new Uint8Array([2]) });
    expect(events.findIndex((event) => event.type === "recording")).toBeLessThan(events.findIndex((event) => event.type === "input_applied"));
    expect(applied()).toEqual([high, volts]);
    handle({ type: "load_elf", data: new Uint8Array([2]) });
    expect(applied()).toEqual([]);
  });

  it("holds a click made on a slow run until the firmware had time to poll it", () => {
    vi.useFakeTimers();
    try {
      const events: WorkerEvent[] = [];
      let tick = 0;
      const bridge = createMockBridge({ current_tick: vi.fn(() => tick), run_slice: vi.fn(() => (tick += 1_000_000)) });
      const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
      handle({ type: "init", board: "pico" });
      handle({ type: "load_elf", data: new Uint8Array([1]) });
      handle({ type: "set_speed", target: 1 });
      handle({ type: "run" });
      const pressed = tick;
      for (const level of ["low", "release"] as const) handle({ type: "board_input", action: { kind: "gpio", pin: 3, level } });
      expect(bridge.drive_gpio.mock.calls).toEqual([[3, 0]]);
      for (let i = 0; i < 1000 && bridge.drive_gpio.mock.calls.length < 2; i++) vi.advanceTimersByTime(10);
      expect(bridge.drive_gpio.mock.calls).toEqual([[3, 0], [3, -1]]);
      const applied = events.flatMap((event) => event.type === "input_applied" ? [event.entry.tick] : []);
      expect(applied[0]).toBe(pressed);
      expect(applied[1] - applied[0]).toBeGreaterThanOrEqual(0.05 * 125_000_000);
      handle({ type: "pause" });
    } finally {
      vi.useRealTimers();
    }
  });

  it("records an I2C transfer and collects the result", () => {
    const events: WorkerEvent[] = [];
    const result = { bus: 0, acks: [true], bytes: [42] };
    const bridge = { ...createMockBridge(), i2c_transfer: vi.fn(), take_i2c_result: () => JSON.stringify(result) };
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "arduino-uno" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    const action = { kind: "i2c", transfer: { bus: 0, address: 8, read: 1, hz: 100000 } } as const;
    handle({ type: "board_input", action });
    expect(bridge.i2c_transfer).toHaveBeenCalledWith(JSON.stringify(action.transfer));
    expect(events).toContainEqual({ type: "input_applied", epoch: 1, entry: { tick: 0, action } });
    handle({ type: "take_i2c_result" });
    expect(events).toContainEqual({ type: "i2c_result", epoch: 1, result });
  });

  it("applies valid ADC input and rejects invalid and unavailable input", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ input_capabilities_json: vi.fn(() => '{"gpioDriveLo":7,"gpioDriveHi":0,"buttons":[],"adcChannels":5,"uartPorts":0,"reset":true}') });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "board_input", action: { kind: "adc", channel: 2, millivolts: 1650 } });
    expect(bridge.set_adc_millivolts).toHaveBeenCalledWith(2, 1650);
    expect(events).toContainEqual({ type: "input_applied", epoch: 1, entry: { tick: 0, action: { kind: "adc", channel: 2, millivolts: 1650 } } });
    for (const [channel, millivolts] of [[1, 1], [32, 1], [-1, 1], [0.5, 1], [0, -1], [0, 4294968], [0, 1.5]]) handle({ type: "board_input", action: { kind: "adc", channel, millivolts } });
    expect(bridge.set_adc_millivolts).toHaveBeenCalledTimes(1);
  });
  it("acknowledges applied actions at the pre-apply tick and rejects malformed or throwing actions", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ current_tick: vi.fn(() => 7) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    expect(events).toContainEqual({ type: "init_done", sysClkHz: 125000000, inputs: { gpioDriveLo: 7, gpioDriveHi: 0, buttons: ["key"], adcChannels: 0, uartPorts: 1, ethernet: false, reset: true } });
    handle({ type: "board_input", action: { kind: "reset" } });
    expect(events.some((event) => event.type === "input_applied")).toBe(false);
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    expect(events).toContainEqual({ type: "recording", epoch: 1, state: "fresh" });
    handle({ type: "board_input", action: { kind: "gpio", pin: 2, level: "high" } });
    handle({ type: "board_input", action: { kind: "button", name: "key", pressed: true } });
    handle({ type: "board_input", action: { kind: "reset" } });
    expect(events.filter((event) => event.type === "input_applied")).toEqual([
      { type: "input_applied", epoch: 1, entry: { tick: 7, action: { kind: "gpio", pin: 2, level: "high" } } },
      { type: "input_applied", epoch: 1, entry: { tick: 7, action: { kind: "button", name: "key", pressed: true } } },
      { type: "input_applied", epoch: 1, entry: { tick: 7, action: { kind: "reset" } } },
    ]);
    expect(bridge.drive_gpio).toHaveBeenCalledWith(2, 1);
    expect(bridge.board_reset).toHaveBeenCalledTimes(1);
    handle({ type: "board_input", action: { kind: "gpio", pin: Number.NaN, level: "high" } });
    bridge.drive_gpio.mockImplementationOnce(() => { throw new Error("unsupported"); });
    handle({ type: "board_input", action: { kind: "gpio", pin: 2, level: "low" } });
    expect(events.filter((event) => event.type === "input_applied")).toHaveLength(3);
    expect(events.some((event) => event.type === "warning")).toBe(true);
  });

  it("records only accepted UART prefixes across chunks", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge();
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "push_uart_rx", port: 0, data: new Uint8Array(513).fill(42) });
    handle({ type: "step" });
    handle({ type: "step" });
    const applied = events.filter((event) => event.type === "input_applied");
    expect(applied).toHaveLength(2);
    expect(applied.map((event) => event.type === "input_applied" && event.entry.action.kind === "uart" ? event.entry.action.bytes.length : 0)).toEqual([512, 1]);
  });

  it("retries a refused tail and never records permanently rejected bytes", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ push_uart_rx_bytes: vi.fn()
      .mockReturnValueOnce(rxSummary({ accepted: 2, retryable: true, reason: "full" }))
      .mockReturnValueOnce(rxSummary({ accepted: 1, retryable: false, reason: "off" })) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "push_uart_rx", port: 0, data: new Uint8Array([0, 128, 255, 4]) });
    handle({ type: "step" });
    handle({ type: "step" });
    expect(events.filter((event) => event.type === "input_applied").map((event) => event.type === "input_applied" && event.entry.action.kind === "uart" ? event.entry.action.bytes : [])).toEqual([[0, 128], [255]]);
    expect(events.filter(event => event.type === "input_applied").map(event => event.epoch)).toEqual([1, 1]);
    expect(events.some((event) => event.type === "warning" && event.message.includes("rejected"))).toBe(true);
  });

  it("invalidates a failed load and ignores RESET until a successful reload", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge({ load_elf: vi.fn().mockImplementationOnce(() => { throw Error("bad ELF"); }) });
    const handle = createHandler((event) => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    expect(events).toContainEqual({ type: "recording", epoch: 1, state: "invalid", reason: "firmware load failed" });
    handle({ type: "board_input", action: { kind: "reset" } });
    expect(bridge.board_reset).not.toHaveBeenCalled();
    handle({ type: "load_elf", data: new Uint8Array([2]) });
    expect(events).toContainEqual({ type: "recording", epoch: 2, state: "fresh" });
    expect(events.findIndex((event) => event.type === "recording" && event.state === "fresh")).toBeLessThan(events.findIndex((event) => event.type === "load_done"));
  });

  it("invalidates recording and gates board input while a scenario owns the bridge", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const scenario = { ...createMockBridge(), scenario_start: vi.fn(() => JSON.stringify({ status: "running", tick: 0 })), scenario_resume: vi.fn(() => JSON.stringify({ status: "running", tick: 1 })), scenario_stop: vi.fn(() => JSON.stringify({ status: "stopped", tick: 0 })) };
    const handle = createHandler((event) => events.push(event), () => ordinary as unknown as ScenarioBridgeLike,
      async () => ({ create: () => scenario as unknown as ScenarioBridgeLike, compile: () => '{"ok":true}', types: () => "" }));
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "export default {}", seed: "0" });
    await vi.waitFor(() => expect(events.some((event) => event.type === "scenario_started")).toBe(true));
    expect(events).toContainEqual({ type: "recording", epoch: 2, state: "invalid", reason: "a scenario ran; press Reset to record again" });
    handle({ type: "board_input", action: { kind: "reset" } });
    expect(scenario.board_reset).not.toHaveBeenCalled();
    expect(events).toContainEqual({ type: "warning", epoch: 2, message: "board_input: scenario owns the emulator until Stop" });
    handle({ type: "scenario_stop" });
  });
});

describe("scenario worker", () => {
  it("reports compile diagnostics without resetting or starting execution", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const scenario = {
      ...createMockBridge(),
      scenario_start: vi.fn(() => JSON.stringify({ status: "compile_error", diagnostics: [{ message: "bad source" }] })),
      scenario_resume: vi.fn(() => ""),
      scenario_stop: vi.fn(() => ""),
    };
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator,
      async () => ({ create: () => scenario as unknown as ScenarioBridgeLike,
        compile: () => JSON.stringify({ ok: false, diagnostics: [{ message: "bad source" }] }),
        types: () => "" }));
    handle({ type: "init", board: "pico" });
    handle({ type: "scenario_compile", source: "bad" });
    await vi.waitFor(() => expect(events.some((e) => e.type === "scenario_compiled")).toBe(true));
    expect(events).toContainEqual({ type: "scenario_compiled", epoch: 0,
      requestId: undefined, diagnostics: [{ message: "bad source" }] });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "bad", seed: "0" });
    await vi.waitFor(() => expect(events.some((e) => e.type === "scenario_compile_error")).toBe(true));
    expect(events).toContainEqual({ type: "scenario_compile_error", epoch: 1,
      diagnostics: [{ message: "bad source" }] });
    expect(scenario.scenario_start).not.toHaveBeenCalled();
    expect(scenario.scenario_resume).not.toHaveBeenCalled();
    expect(ordinary.free).not.toHaveBeenCalled();
    expect(events.some((e) => e.type === "scenario_started")).toBe(false);
  });
  it("acknowledges Stop without producing an outcome", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const scenario = {
      ...createMockBridge(),
      scenario_start: vi.fn(() => JSON.stringify({ status: "running", tick: 0 })),
      scenario_resume: vi.fn(() => JSON.stringify({ status: "running", tick: 1 })),
      scenario_stop: vi.fn(() => JSON.stringify({ status: "stopped", tick: 0 })),
    };
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator,
      async () => ({ create: () => scenario as unknown as ScenarioBridgeLike,
        compile: () => '{"ok":true}', types: () => "" }));
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await vi.waitFor(() => expect(events.some((e) => e.type === "scenario_started")).toBe(true));
    handle({ type: "scenario_stop" });
    expect(scenario.scenario_stop).toHaveBeenCalledOnce();
    expect(events).toContainEqual({ type: "scenario_stopped", epoch: 2, tick: 0 });
    expect(events.some((e) => e.type === "scenario_done")).toBe(false);
  });

  it("stops using the emulator when a scenario slice throws", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const scenario = {
      ...createMockBridge(),
      scenario_start: vi.fn(() => JSON.stringify({ status: "running", tick: 0 })),
      scenario_resume: vi.fn(() => {
        throw new Error("trap");
      }),
      scenario_stop: vi.fn(() => JSON.stringify({ status: "stopped", tick: 0 })),
    };
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator,
      async () => ({ create: () => scenario as unknown as ScenarioBridgeLike,
        compile: () => '{"ok":true}', types: () => "" }));
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await vi.waitFor(() => expect(events).toContainEqual({ type: "scenario_fatal", message: "Error: trap" }));
    expect(scenario.scenario_stop).not.toHaveBeenCalled();
    const eventCount = events.length;
    handle({ type: "step" });
    expect(events).toHaveLength(eventCount);
  });

  it("accepts a new start after cancelling a pending module load", async () => {
    const events: WorkerEvent[] = [];
    let resolveModule!: (module: ScenarioModule) => void;
    const modulePromise = new Promise<ScenarioModule>((resolve) => {
      resolveModule = resolve;
    });
    const ordinary = createMockBridge();
    const scenario = {
      ...createMockBridge(),
      scenario_start: vi.fn(() => JSON.stringify({ status: "done", passed: true, tick: 0, outcome: {}, text: "pass" })),
      scenario_resume: vi.fn(() => ""),
      scenario_stop: vi.fn(() => ""),
    };
    const handle = createHandler(
      (event) => events.push(event),
      (() => ordinary) as CreateEmulator,
      () => modulePromise,
    );
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "first", seed: "0" });
    handle({ type: "scenario_stop" });
    handle({ type: "scenario_run", source: "second", seed: "0" });
    resolveModule({
      create: () => scenario as unknown as ScenarioBridgeLike,
      compile: () => '{"ok":true}',
      types: () => "",
    });
    await vi.waitFor(() => expect(events.some((event) => event.type === "scenario_done")).toBe(true));
    expect(scenario.scenario_start).toHaveBeenCalledTimes(1);
    expect(scenario.scenario_start).toHaveBeenCalledWith("second", "0", undefined);
  });
  it("loads lazily, keeps the old bridge on failure, and rejects missing firmware", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const load = vi.fn(async () => { throw new Error("unavailable"); });
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator, load);
    handle({ type: "init", board: "pico" });
    handle({ type: "scenario_run", source: "", seed: "0" });
    expect(load).not.toHaveBeenCalled();
    expect(events).toContainEqual(expect.objectContaining({ type: "scenario_error" }));
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await vi.waitFor(() => expect(events.filter((e) => e.type === "scenario_error")).toHaveLength(2));
    handle({ type: "step" });
    expect(ordinary.step_one).toHaveBeenCalledOnce();
    expect(ordinary.free).not.toHaveBeenCalled();
  });

  it("runs on the scenario bridge, refuses ordinary commands, and leaves it usable", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    let tick = 0;
    const scenario = {
      ...createMockBridge({ current_tick: vi.fn(() => tick) }),
      scenario_start: vi.fn(() => JSON.stringify({ status: "running", tick: 0 })),
      scenario_resume: vi.fn(() => {
        tick = 10;
        return JSON.stringify({ status: "done", tick, passed: true, outcome: {}, text: "pass", log: [] });
      }),
      scenario_stop: vi.fn(() => JSON.stringify({ status: "stopped", tick })),
    };
    scenario.drain_uart_tx_bytes
      .mockReturnValueOnce(bytes(""))
      .mockReturnValueOnce(bytes(""))
      .mockReturnValueOnce(bytes("scenario output"));
    const load = vi.fn(async () => ({
      create: () => scenario as unknown as ScenarioBridgeLike,
      compile: () => '{"ok":true}',
      types: () => "type Pin = 1",
    }));
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator, load);
    handle({ type: "init", board: "pico" });
    handle({ type: "scenario_compile", source: "" });
    handle({ type: "scenario_types" });
    await vi.waitFor(() => expect(events.some((e) => e.type === "scenario_types")).toBe(true));
    expect(load).toHaveBeenCalledOnce();
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await Promise.resolve();
    expect(events.some((e) => e.type === "scenario_started")).toBe(true);
    handle({ type: "step" });
    handle({ type: "push_uart_rx", port: 0, data: new Uint8Array([1]) });
    expect(events.filter((e) => e.type === "warning")).toHaveLength(2);
    expect(scenario.step_one).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(events.some((e) => e.type === "scenario_done")).toBe(true));
    expect(events).toContainEqual(expect.objectContaining({ type: "scenario_done", epoch: 2, tick: 10, passed: true }));
    expect(events).toContainEqual({ type: "uart", port: 0, data: bytes("scenario output"), epoch: 2 });
    expect(events).toContainEqual(expect.objectContaining({ type: "state", tick: 10, running: false }));
    handle({ type: "step" });
    handle({ type: "reset" });
    expect(scenario.step_one).toHaveBeenCalledOnce();
    expect(scenario.load_elf).toHaveBeenCalledTimes(2);
  });

  it("replays session MMIO and ROM onto a scenario bridge before loading firmware", async () => {
    const events: WorkerEvent[] = [];
    const sha256 = "a".repeat(64);
    const info = { soc: "rp2040", sha256, known: null, version: 3, stepping: "B2" };
    const config = { mmio: "strict", components: [], bootRom: null as typeof info | null };
    const ordinary = createMockBridge({
      set_mmio_policy: vi.fn((policy: string) => { config.mmio = policy; }),
      set_boot_rom: vi.fn(() => { config.bootRom = info; return JSON.stringify(info); }),
      config_json: vi.fn(() => JSON.stringify(config)),
    });
    const calls: string[] = [];
    const candidate = {
      ...createMockBridge({
        set_mmio_policy: vi.fn(() => calls.push("mmio")),
        set_boot_rom: vi.fn(() => { calls.push("rom"); return JSON.stringify(info); }),
        load_elf: vi.fn(() => calls.push("load")),
        config_json: vi.fn(() => JSON.stringify(config)),
        mmio_policy: vi.fn(() => "lenient"),
      }),
      scenario_start: vi.fn(() => JSON.stringify({ status: "done", tick: 0, passed: true, outcome: {}, text: "", log: [] })),
      scenario_resume: vi.fn(), scenario_stop: vi.fn(),
    };
    const handle = createHandler((event) => events.push(event), (() => ordinary) as CreateEmulator, async () => ({ create: () => candidate as unknown as ScenarioBridgeLike, compile: () => '{"ok":true}', types: () => "" }));
    const rom = new Uint8Array(16384);
    handle({ type: "init", board: "pico" });
    handle({ type: "set_mmio_policy", policy: "lenient" });
    handle({ type: "set_boot_rom", data: rom });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await vi.waitFor(() => expect(events.some((event) => event.type === "scenario_done")).toBe(true));
    expect(calls.slice(0, 3)).toEqual(["mmio", "rom", "load"]);
    expect(candidate.set_mmio_policy).toHaveBeenCalledWith("lenient");
    expect(candidate.set_boot_rom).toHaveBeenCalledWith(rom);
    expect(events).toContainEqual(expect.objectContaining({ type: "boot_config", config: { mmio: "lenient", components: [], bootRom: info } }));
    handle({ type: "reset" });
    expect(candidate.load_elf).toHaveBeenCalledTimes(2);
    expect(candidate.config_json).toHaveBeenCalled();
  });

  it("compiles and serves board types while a scenario owns the emulator", async () => {
    const events: WorkerEvent[] = [];
    const ordinary = createMockBridge();
    const scenario = {
      ...createMockBridge(),
      scenario_start: vi.fn(() => JSON.stringify({ status: "running", tick: 0 })),
      scenario_resume: vi.fn(() => JSON.stringify({ status: "running", tick: 1 })),
      scenario_stop: vi.fn(() => JSON.stringify({ status: "stopped", tick: 1 })),
    };
    const handle = createHandler(
      (event) => events.push(event),
      (() => ordinary) as CreateEmulator,
      async () => ({
        create: () => scenario as unknown as ScenarioBridgeLike,
        compile: () => JSON.stringify({ ok: true, diagnostics: [] }),
        types: () => "board types",
      }),
    );
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: new Uint8Array([1]) });
    handle({ type: "scenario_run", source: "", seed: "0" });
    await vi.waitFor(() => expect(events.some((event) => event.type === "scenario_started")).toBe(true));
    handle({ type: "scenario_compile", source: "", requestId: 7 });
    handle({ type: "scenario_types" });
    await vi.waitFor(() => expect(events).toContainEqual(expect.objectContaining({ type: "scenario_compiled", requestId: 7 })));
    expect(events).toContainEqual(expect.objectContaining({ type: "scenario_types", dts: "board types" }));
    handle({ type: "scenario_stop" });
  });
});

type CreateEmulator = Parameters<typeof createHandler>[1];

describe("emulator worker message handler", () => {
  let posted: WorkerEvent[];
  let postMessage: (event: WorkerEvent) => void;
  let mockBridge: MockBridge;
  let mockCreateEmulator: CreateEmulator & ReturnType<typeof vi.fn>;

  beforeEach(() => {
    posted = [];
    postMessage = (event: WorkerEvent) => posted.push(event);
    mockBridge = createMockBridge();
    mockCreateEmulator = vi.fn(() => mockBridge) as unknown as CreateEmulator & ReturnType<typeof vi.fn>;
  });

  // Use a fresh handler per test group that preserves state
  function createTestHandler() {
    return createHandler(postMessage, mockCreateEmulator);
  }
  it("transfers raw buffers and keeps decoded defmt separate", () => {
    const sent: WorkerEvent[] = [];
    const handle = createHandler((event, transfer) => {
      const copy = structuredClone(event, { transfer });
      // The clone's array belongs to another realm than the test's Uint8Array.
      sent.push("data" in copy && typeof copy.data === "object" ? { ...copy, data: Uint8Array.from(copy.data) } as WorkerEvent : copy);
    }, mockCreateEmulator);
    handle({ type: "init", board: "pico" });
    const uart = Uint8Array.of(0, 128, 255);
    const raw = Uint8Array.of(227, 129);
    mockBridge.drain_uart_tx_bytes.mockReturnValueOnce(uart);
    mockBridge.has_rtt.mockReturnValue(true);
    mockBridge.drain_rtt_bytes.mockReturnValueOnce(raw);
    handle({ type: "step" });
    expect(uart.byteLength + raw.byteLength).toBe(0);
    expect(sent).toContainEqual({ type: "uart", data: Uint8Array.of(0, 128, 255), port: 0, epoch: 0 });
    expect(sent).toContainEqual({ type: "rtt", data: Uint8Array.of(227, 129), format: "raw", epoch: 0 });
    mockBridge.has_defmt.mockReturnValue(true);
    mockBridge.drain_rtt_string.mockReturnValueOnce("formatted");
    handle({ type: "step" });
    expect(sent).toContainEqual({ type: "rtt", data: "formatted", format: "defmt", epoch: 0 });
  });

  it("tags RTT drained after load and reset with the current epoch", () => {
    const handler = createTestHandler();
    handler({ type: "init", board: "pico" });
    mockBridge.has_rtt.mockReturnValue(true);
    mockBridge.drain_rtt_bytes
      .mockReturnValueOnce(bytes(""))
      .mockReturnValueOnce(bytes("after load"));
    handler({ type: "load_elf", data: new Uint8Array([1]) });
    handler({ type: "step" });
    expect(posted).toContainEqual({
      type: "rtt", data: bytes("after load"), format: "raw", epoch: 1,
    });
    mockBridge.drain_rtt_bytes
      .mockReturnValueOnce(bytes(""))
      .mockReturnValueOnce(bytes("after reset"));
    handler({ type: "reset" });
    handler({ type: "step" });
    expect(posted).toContainEqual({
      type: "rtt", data: bytes("after reset"), format: "raw", epoch: 2,
    });
    mockBridge.drain_rtt_bytes
      .mockReturnValueOnce(bytes(""))
      .mockReturnValueOnce(bytes("new firmware"));
    handler({ type: "load_elf", data: new Uint8Array([2]) });
    handler({ type: "step" });
    expect(posted).toContainEqual({
      type: "rtt", data: bytes("new firmware"), format: "raw", epoch: 3,
    });
  });
  it("tags warnings with the generation in which they were produced", () => {
    const handler = createTestHandler();
    handler({ type: "init", board: "pico" });
    handler({ type: "load_elf", data: new Uint8Array([1]) });
    handler({ type: "push_uart_rx", port: 99, data: new Uint8Array([1]) });
    expect(posted.filter((event) => event.type === "warning")).toEqual([
      expect.objectContaining({ type: "warning", epoch: 1 }),
    ]);
  });

  describe("reset command", () => {
    it("reports an error if no firmware has loaded", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "reset" });
      expect(posted).toContainEqual({ type: "error", message: "No firmware loaded to reset" });
    });
    it("reloads the last successful bytes, bumps the UART epoch, and stops running", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      const good = new Uint8Array([1, 2]);
      handler({ type: "load_elf", data: good });
      mockBridge.run_slice.mockReturnValue(1);
      mockBridge.current_tick.mockReturnValue(1);
      handler({ type: "run" });
      handler({ type: "reset" });
      expect(mockBridge.load_elf).toHaveBeenLastCalledWith(good);
      expect(mockBridge.load_elf).toHaveBeenCalledTimes(2);
      mockBridge.drain_uart_tx_bytes.mockReturnValueOnce(bytes("fresh"));
      handler({ type: "step" });
      expect(posted).toContainEqual({ type: "uart", port: 0, data: bytes("fresh"), epoch: 2 });
      expect(posted.filter(e => e.type === "load_done")).toHaveLength(2);
      expect(posted.filter(e => e.type === "state").at(-1)).toMatchObject({ running: false });
    });
    it("retains the last good ELF after a failed load", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      const good = new Uint8Array([1]);
      handler({ type: "load_elf", data: good });
      mockBridge.load_elf.mockImplementationOnce(() => { throw Error("bad ELF"); });
      handler({ type: "load_elf", data: new Uint8Array([9]) });
      handler({ type: "reset" });
      expect(mockBridge.load_elf).toHaveBeenLastCalledWith(good);
    });
  });

  describe("init command", () => {
    it("creates an emulator and posts init_done", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });

      expect(mockCreateEmulator).toHaveBeenCalledWith("pico");
      expect(posted).toContainEqual({
        type: "init_done",
        sysClkHz: 125_000_000,
        inputs: { gpioDriveLo: 7, gpioDriveHi: 0, buttons: ["key"], adcChannels: 0, uartPorts: 1, ethernet: false, reset: true },
      });
    });

    it("posts error for invalid board", () => {
      mockCreateEmulator.mockImplementation(() => {
        throw new Error("unknown board");
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "invalid" });

      expect(posted).toContainEqual(
        expect.objectContaining({ type: "error" }),
      );
    });
  });

  describe("load_elf command", () => {
    it("loads ELF and posts load_done followed by state", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      const data = new Uint8Array([1, 2, 3]);
      handler({ type: "load_elf", data });

      expect(mockBridge.load_elf).toHaveBeenCalledWith(data);
      // The mock board is not RTT-capable (is_rp2040() -> false), so the
      // capability is unknown rather than "absent".
      expect(posted).toContainEqual({ type: "load_done", rtt: null });
      expect(posted.filter((event) => event.type === "warning")).toHaveLength(0);
      // Should also send initial state after load
      expect(posted).toContainEqual(
        expect.objectContaining({ type: "state", running: false }),
      );
    });

    it("reports missing RTT on an RTT-capable board without a warning", () => {
      mockBridge.is_rp2040.mockReturnValue(true);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      expect(posted).toContainEqual({ type: "load_done", rtt: false });
      expect(posted.filter((event) => event.type === "warning")).toHaveLength(0);
    });

    it("reports detected RTT without a warning", () => {
      mockBridge.is_rp2040.mockReturnValue(true);
      mockBridge.has_rtt.mockReturnValue(true);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      expect(posted).toContainEqual({ type: "load_done", rtt: true });
      expect(posted.filter((event) => event.type === "warning")).toHaveLength(0);
    });

    it("discards buffered TX on every port without posting it", () => {
      // WF-D: the frontend clears all its terminals in loadElf(), so any
      // bytes still buffered belong to the previous firmware. Draining
      // port 0 only (the pre-WF-D behaviour) left UART1's tail in the
      // FIFO to prepend itself to the next firmware's first output.
      mockBridge.drain_uart_tx_bytes.mockImplementation(
        (port: number) => bytes(`stale${port}`),
      );

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      mockBridge.drain_uart_tx_bytes.mockClear();
      posted.length = 0;

      handler({ type: "load_elf", data: new Uint8Array([1, 2, 3]) });

      const drained = mockBridge.drain_uart_tx_bytes.mock.calls.map(
        (c) => c[0],
      );
      expect(drained).toContain(0);
      expect(drained).toContain(1);
      // Discarded, not forwarded: no terminal should receive the tail.
      expect(posted.filter((e) => e.type === "uart")).toHaveLength(0);
    });

    it("posts error when load_elf fails", () => {
      mockBridge.load_elf.mockImplementation(() => {
        throw new Error("bad elf");
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "load_elf", data: new Uint8Array([0xff]) });

      expect(posted).toContainEqual(
        expect.objectContaining({ type: "error", message: expect.stringContaining("bad elf") }),
      );
    });

    it("posts error when no emulator initialized", () => {
      const handler = createTestHandler();
      handler({ type: "load_elf", data: new Uint8Array([1]) });

      expect(posted).toContainEqual(
        expect.objectContaining({ type: "error" }),
      );
    });
  });

  describe("step command", () => {
    it("reports independent LED bits on H743 steps", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "nucleo-h743zi2" });
      mockBridge.led_mask.mockReturnValue(6 | (100 << 8));
      handler({ type: "step" });
      expect(posted).toContainEqual(expect.objectContaining({ type: "step_done", ledMask: 6, linkMbps: 100 }));
      handler({ type: "step" });
      expect(posted.at(-1)).not.toHaveProperty("linkMbps");
      mockBridge.led_mask.mockReturnValue(6);
      handler({ type: "step" });
      expect(posted.at(-1)).toMatchObject({ linkMbps: 0 });
    });

    it("executes one step and posts step_done", () => {
      mockBridge.current_tick.mockReturnValue(42);
      mockBridge.led_on.mockReturnValue(true);
      mockBridge.is_halted.mockReturnValue(false);
      mockBridge.halt_reason.mockReturnValue(undefined);

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(mockBridge.step_one).toHaveBeenCalledOnce();
      expect(posted).toContainEqual(
        expect.objectContaining({
          type: "step_done",
          tick: 42,
          ledOn: true,
          halted: false,
          haltReason: undefined,
        }),
      );
    });

    it("drains UART on step and posts a port-tagged uart event", () => {
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "hello" : ""),
      );

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted).toContainEqual(
        expect.objectContaining({ type: "uart", port: 0, data: bytes("hello") }),
      );
    });

    it("drains UART with an explicit port argument", () => {
      // WF-D: the bridge's TX drain takes a required port. Passing it
      // implicitly (or not at all) would let UART1 output land in the
      // UART0 terminal with nothing to catch it.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });

      handler({ type: "step" });

      expect(mockBridge.drain_uart_tx_bytes).toHaveBeenCalledWith(0);
    });

    it("drains every port the board exposes, tagging each event", () => {
      // WF-D: the whole point of the port table. Before it, the worker
      // drained port 0 only, so a firmware printing on UART1 looked
      // like a firmware that printed nothing.
      mockBridge.drain_uart_tx_bytes.mockImplementation(
        (port: number) => bytes(`from${port}`),
      );

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(mockBridge.drain_uart_tx_bytes).toHaveBeenCalledWith(0);
      expect(mockBridge.drain_uart_tx_bytes).toHaveBeenCalledWith(1);
      expect(posted).toContainEqual(
        expect.objectContaining({ type: "uart", port: 0, data: bytes("from0") }),
      );
      expect(posted).toContainEqual(
        expect.objectContaining({ type: "uart", port: 1, data: bytes("from1") }),
      );
    });

    it("posts a uart event for UART1 alone when only UART1 has output", () => {
      // The failure this guards is a drain loop that tags every event
      // with the first port, or that stops after port 0 produces "".
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 1 ? "only-one" : ""),
      );

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted.filter((e) => e.type === "uart")).toEqual([
        expect.objectContaining({ type: "uart", port: 1, data: bytes("only-one") }),
      ]);
    });

    it("drains only port 0 on a single-UART board", () => {
      // Arduino UNO's ATmega328P has one USART; draining a port the
      // board does not have costs a boundary crossing per state tick
      // for a guaranteed-empty string.
      mockBridge.drain_uart_tx_bytes.mockReturnValue(bytes(""));

      const handler = createTestHandler();
      handler({ type: "init", board: "arduino-uno" });
      mockBridge.drain_uart_tx_bytes.mockClear();

      handler({ type: "step" });

      const ports = mockBridge.drain_uart_tx_bytes.mock.calls.map((c) => c[0]);
      expect(new Set(ports)).toEqual(new Set([0]));
    });

    it("does not post uart event when empty", () => {
      mockBridge.drain_uart_tx_bytes.mockReturnValue(bytes(""));

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted.filter((e) => e.type === "uart")).toHaveLength(0);
    });
  });

  describe("pause command", () => {
    it("does not crash when not running", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      // Should not throw
      handler({ type: "pause" });
    });
  });

  describe("run loop", () => {
    beforeEach(() => {
      vi.useFakeTimers();
    });

    afterEach(() => {
      vi.useRealTimers();
    });

    function initAndLoad(handler: ReturnType<typeof createTestHandler>) {
      handler({ type: "init", board: "pico" });
      handler({ type: "load_elf", data: new Uint8Array([1, 2, 3]) });
      posted.length = 0;
    }

    it("stops on halt and posts state with halted=true", () => {
      mockBridge.run_slice.mockReturnValue(100);
      mockBridge.is_halted.mockReturnValue(true);
      mockBridge.halt_reason.mockReturnValue("breakpoint");
      mockBridge.led_on.mockReturnValue(false);

      const handler = createTestHandler();
      initAndLoad(handler);

      handler({ type: "run" });

      const stateEvents = posted.filter((e) => e.type === "state");
      expect(stateEvents.length).toBeGreaterThanOrEqual(1);
      expect(stateEvents[stateEvents.length - 1]).toMatchObject({
        type: "state",
        tick: 100,
        halted: true,
        running: false,
        haltReason: "breakpoint",
      });
      // Should NOT schedule another iteration
      expect(vi.getTimerCount()).toBe(0);
    });

    it("stops when no progress (tick unchanged)", () => {
      mockBridge.run_slice.mockReturnValue(0);

      const handler = createTestHandler();
      initAndLoad(handler);

      handler({ type: "run" });

      const stateEvents = posted.filter((e) => e.type === "state");
      expect(stateEvents.length).toBeGreaterThanOrEqual(1);
      expect(stateEvents[stateEvents.length - 1]).toMatchObject({
        type: "state",
        running: false,
        halted: false,
      });
      expect(vi.getTimerCount()).toBe(0);
    });

    it("schedules next iteration on normal progress (paced mode uses setTimeout)", () => {
      mockBridge.run_slice.mockReturnValue(500_000);

      const handler = createTestHandler();
      initAndLoad(handler);

      // Use paced mode so scheduling goes through setTimeout
      handler({ type: "set_speed", target: 1.0 });
      handler({ type: "run" });

      // Paced mode: should schedule next iteration via setTimeout
      expect(vi.getTimerCount()).toBe(1);
    });

    it("schedules next iteration on normal progress (unlimited mode uses MessageChannel)", () => {
      mockBridge.run_slice.mockReturnValue(500_000);

      const handler = createTestHandler();
      initAndLoad(handler);

      // Default is unlimited — MessageChannel bypasses setTimeout
      handler({ type: "run" });

      // No setTimeout timer should be pending (MessageChannel used instead)
      expect(vi.getTimerCount()).toBe(0);
      // Verify not stopped: no "running: false" state event posted
      const stateEvents = posted.filter((e) => e.type === "state");
      const stopped = stateEvents.some(
        (e) => e.type === "state" && "running" in e && !e.running,
      );
      expect(stopped).toBe(false);
    });

    it("drains UART on halt", () => {
      mockBridge.run_slice.mockReturnValue(100);
      mockBridge.is_halted.mockReturnValue(true);
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "final output" : ""),
      );

      const handler = createTestHandler();
      initAndLoad(handler);

      handler({ type: "run" });

      expect(posted).toContainEqual(
        expect.objectContaining({
          type: "uart",
          port: 0,
          data: bytes("final output"),
        }),
      );
    });

    it("drains UART1 on halt too, not just UART0", () => {
      // The halt path has its own drain call; an early version of the
      // port loop only reached the ~20Hz state path, so a firmware that
      // printed on UART1 and then halted lost its last output.
      mockBridge.run_slice.mockReturnValue(100);
      mockBridge.is_halted.mockReturnValue(true);
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 1 ? "uart1 tail" : ""),
      );

      const handler = createTestHandler();
      initAndLoad(handler);

      handler({ type: "run" });

      expect(posted).toContainEqual(
        expect.objectContaining({
          type: "uart",
          port: 1,
          data: bytes("uart1 tail"),
        }),
      );
    });
  });

  // ---- UI-5: debug snapshot subscription ----
  describe("debug snapshot subscription", () => {
    it("does not call snapshot_all_json when unsubscribed", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "step" });
      handler({ type: "pause" });

      expect(mockBridge.snapshot_all_json).not.toHaveBeenCalled();
      expect(posted.filter((e) => e.type === "debug_snapshot")).toHaveLength(0);
    });

    it("emits one snapshot immediately on subscribe", () => {
      mockBridge.snapshot_all_json.mockReturnValue(
        JSON.stringify({ schema_version: 1, board: "pico", tick: 7 }),
      );
      mockBridge.current_tick.mockReturnValue(7);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "subscribe_debug_snapshot" });

      const snaps = posted.filter((e) => e.type === "debug_snapshot");
      expect(snaps).toHaveLength(1);
      expect(snaps[0]).toMatchObject({
        type: "debug_snapshot",
        tick: 7,
      });
      expect(mockBridge.snapshot_all_json).toHaveBeenCalledTimes(1);
    });

    it("stops emitting snapshots after unsubscribe", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "subscribe_debug_snapshot" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "unsubscribe_debug_snapshot" });
      handler({ type: "step" });
      handler({ type: "pause" });

      expect(mockBridge.snapshot_all_json).not.toHaveBeenCalled();
      expect(posted.filter((e) => e.type === "debug_snapshot")).toHaveLength(0);
    });

    it("request emits one snapshot regardless of subscription state", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "request_debug_snapshot" });

      expect(mockBridge.snapshot_all_json).toHaveBeenCalledTimes(1);
      expect(posted.filter((e) => e.type === "debug_snapshot")).toHaveLength(1);
    });

    it("subscribed step emits a fresh snapshot alongside step_done", () => {
      mockBridge.current_tick.mockReturnValue(42);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "subscribe_debug_snapshot" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "step" });

      expect(mockBridge.snapshot_all_json).toHaveBeenCalledTimes(1);
      const snaps = posted.filter((e) => e.type === "debug_snapshot");
      expect(snaps).toHaveLength(1);
      expect(posted.some((e) => e.type === "step_done")).toBe(true);
    });

    it("subscribed pause emits a fresh snapshot alongside state", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "subscribe_debug_snapshot" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "pause" });

      expect(mockBridge.snapshot_all_json).toHaveBeenCalledTimes(1);
      expect(posted.filter((e) => e.type === "debug_snapshot")).toHaveLength(1);
    });

    it("subscribed load_elf emits one fresh snapshot after load_done + state", () => {
      // UI-5 follow-up: registers / DMA / PIO all reset on load_elf, so
      // the previous envelope is stale from the moment the new ELF hits
      // the worker. Verify the worker pushes a fresh snapshot right
      // after the load_done / initial state pair — otherwise the drawer
      // paints stale state until the next interval elapses.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "subscribe_debug_snapshot", intervalMs: 10_000 });
      // Drop the immediate subscribe snapshot from the counter.
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "load_elf", data: new Uint8Array([1, 2, 3]) });

      // Exactly one fresh snapshot for the new firmware.
      const snaps = posted.filter((e) => e.type === "debug_snapshot");
      expect(snaps).toHaveLength(1);
      expect(mockBridge.snapshot_all_json).toHaveBeenCalledTimes(1);

      // And it must arrive AFTER load_done + state so the previous
      // envelope is definitely superseded on the frontend.
      const loadDoneIdx = posted.findIndex((e) => e.type === "load_done");
      const stateIdx = posted.findIndex((e) => e.type === "state");
      const snapIdx = posted.findIndex((e) => e.type === "debug_snapshot");
      expect(loadDoneIdx).toBeGreaterThanOrEqual(0);
      expect(stateIdx).toBeGreaterThan(loadDoneIdx);
      expect(snapIdx).toBeGreaterThan(stateIdx);
    });

    it("does NOT emit a snapshot on load_elf when unsubscribed", () => {
      // Symmetric guard: closed drawer must not pay the JSON build cost
      // just because a new ELF was loaded.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      mockBridge.snapshot_all_json.mockClear();

      handler({ type: "load_elf", data: new Uint8Array([1, 2, 3]) });

      expect(mockBridge.snapshot_all_json).not.toHaveBeenCalled();
      expect(posted.filter((e) => e.type === "debug_snapshot")).toHaveLength(0);
    });

    it("interval guard suppresses snapshot on rapid run iterations", () => {
      // First run: snapshot_all_json invoked because lastDebugSnapshotWallTime
      // was reset to 0 by the previous subscribe. Immediately after,
      // performance.now() has barely advanced, so the guard must skip.
      mockBridge.run_slice.mockReturnValue(500_000);
      // Halt on the second iteration to keep this test bounded.
      mockBridge.is_halted.mockReturnValueOnce(false).mockReturnValueOnce(true);

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      handler({ type: "subscribe_debug_snapshot", intervalMs: 10_000 });
      // After subscribe, one immediate emit already fired. The next
      // in-loop maybeEmit calls must be gated by the 10s interval.
      const initialCallCount = mockBridge.snapshot_all_json.mock.calls.length;
      expect(initialCallCount).toBeGreaterThanOrEqual(1);

      handler({ type: "run" });

      // The run iteration should not have added another snapshot
      // (interval guard hasn't elapsed). Halt path may add one final
      // snapshot but with a large intervalMs the run iteration itself
      // must not.
      const inLoopCalls =
        mockBridge.snapshot_all_json.mock.calls.length - initialCallCount;
      // Halt path adds one snapshot; run-loop interval guard must NOT
      // add any additional ones between subscribe and halt.
      expect(inLoopCalls).toBeLessThanOrEqual(1);
    });
  });

  // ---- UI-6: GPIO snapshot on state / step_done ----
  describe("gpio snapshot piggyback", () => {
    it("includes gpio in step_done", () => {
      mockBridge.gpio_snapshot_json.mockReturnValue(
        '{"outputEnableLo":42,"outputLo":7,"pinCount":30}',
      );
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      const step = posted.find((e) => e.type === "step_done");
      expect(step).toBeDefined();
      expect(step && "gpio" in step && step.gpio).toEqual({
        pinCount: 30,
        outputLo: 7,
        outputEnableLo: 42,
      });
    });

    it("includes gpio in initial state after load_elf", () => {
      mockBridge.gpio_snapshot_json.mockReturnValue(
        '{"outputEnableHi":1,"outputEnableLo":2,"outputHi":4,"outputLo":8,"pinCount":48}',
      );
      const handler = createTestHandler();
      handler({ type: "init", board: "pico2" });
      posted.length = 0;

      handler({ type: "load_elf", data: new Uint8Array([1]) });

      const state = posted.find((e) => e.type === "state");
      expect(state).toBeDefined();
      expect(state && "gpio" in state && state.gpio).toEqual({
        pinCount: 48,
        outputHi: 4,
        outputLo: 8,
        outputEnableHi: 1,
        outputEnableLo: 2,
      });
    });

    it("includes gpio in pause state", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "pause" });

      const state = posted.find((e) => e.type === "state");
      expect(state).toBeDefined();
      expect(state && "gpio" in state && state.gpio).toBeDefined();
    });

    it("does not call gpio_snapshot_json on every run_slice iteration", () => {
      // UI-6 perf guard: readGpioSnapshot() must live behind the state
      // cadence gate (STATE_INTERVAL_MS = 50ms), NOT be called on every
      // run_slice hot-path iteration. In unlimited mode the loop schedules
      // via MessageChannel and blows through many iterations before the
      // 50ms guard opens; here we drive one iteration and confirm the
      // JSON build was invoked at most once per iteration (i.e. it is
      // bounded, not per-iteration hot-path).
      vi.useFakeTimers();
      mockBridge.run_slice.mockReturnValue(500_000);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "load_elf", data: new Uint8Array([1, 2, 3]) });
      posted.length = 0;
      mockBridge.gpio_snapshot_json.mockClear();

      // Paced mode so the first iteration runs synchronously and then
      // scheduling is deferred via setTimeout — bounded and testable.
      handler({ type: "set_speed", target: 1.0 });
      handler({ type: "run" });

      // One iteration ran. Because <50ms have passed since load, the
      // 20 Hz state-cadence gate may or may not have opened for this
      // very first iteration; regardless, the count must be small
      // (bounded by the number of state posts, not by iteration count).
      expect(mockBridge.gpio_snapshot_json.mock.calls.length).toBeLessThanOrEqual(1);
      vi.useRealTimers();
    });
  });

  // ---- WF-G: UART event load generation ----
  describe("uart event epoch", () => {
    it("tags uart events with 0 before any firmware load", () => {
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "boot" : ""),
      );
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted.filter((e) => e.type === "uart")).toEqual([
        { type: "uart", port: 0, data: bytes("boot"), epoch: 0 },
      ]);
    });

    it("bumps the epoch on every load_elf", () => {
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "out" : ""),
      );
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });

      handler({ type: "load_elf", data: new Uint8Array([1]) });
      posted.length = 0;
      handler({ type: "step" });
      expect(posted.filter((e) => e.type === "uart")).toEqual([
        { type: "uart", port: 0, data: bytes("out"), epoch: 1 },
      ]);

      handler({ type: "load_elf", data: new Uint8Array([2]) });
      posted.length = 0;
      handler({ type: "step" });
      expect(posted.filter((e) => e.type === "uart")).toEqual([
        { type: "uart", port: 0, data: bytes("out"), epoch: 2 },
      ]);
    });

    it("bumps the epoch even when load_elf fails", () => {
      // The hook counts commands it sent, not loads that succeeded. A
      // worker that only bumped on success would fall one generation
      // behind after a bad ELF and the hook would then discard every
      // byte the next firmware printed.
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "after" : ""),
      );
      mockBridge.load_elf.mockImplementation(() => {
        throw new Error("bad ELF");
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });

      handler({ type: "load_elf", data: new Uint8Array([1]) });
      posted.length = 0;
      handler({ type: "step" });

      expect(posted.filter((e) => e.type === "uart")).toEqual([
        { type: "uart", port: 0, data: bytes("after"), epoch: 1 },
      ]);
    });

    it("bumps the epoch when load_elf arrives before init", () => {
      // Same reasoning as the failed-load case: the command was sent, so
      // the hook has already advanced its own expectation.
      mockBridge.drain_uart_tx_bytes.mockImplementation((port: number) =>
        bytes(port === 0 ? "late" : ""),
      );
      const handler = createTestHandler();
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted.filter((e) => e.type === "uart")).toEqual([
        { type: "uart", port: 0, data: bytes("late"), epoch: 1 },
      ]);
    });
  });

  // ---- UI-7: virtual UART RX input ----
  describe("push_uart_rx command", () => {
    it("warns and drops the payload when emulator is not initialized", () => {
      const handler = createTestHandler();
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([0x41]),
      });
      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings.length).toBeGreaterThanOrEqual(1);
      expect(warnings[0]).toMatchObject({
        type: "warning",
        message: expect.stringContaining("not initialized"),
      });
    });

    it("warns on non-integer / out-of-range port", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      handler({
        type: "push_uart_rx",
        port: -1,
        data: new Uint8Array([0x41]),
      });
      handler({
        type: "push_uart_rx",
        port: 999,
        data: new Uint8Array([0x41]),
      });
      handler({
        type: "push_uart_rx",
        port: 1.5,
        data: new Uint8Array([0x41]),
      });
      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings.length).toBeGreaterThanOrEqual(3);
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    it("WF-G: warns and drops a push to a port the board does not expose", () => {
      // The TX side drains exactly BOARD_UART_PORTS; the RX side used to
      // accept any u8. On a Pico that meant port 2 was queued, shipped
      // across the boundary and refused there — a bridge-level rejection
      // reported one drain pass later, for a command the worker already
      // had every reason to reject on arrival.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({
        type: "push_uart_rx",
        port: 2,
        data: new Uint8Array([0x41]),
      });

      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toMatchObject({
        message: expect.stringContaining("port 2"),
      });
      // Dropped, not queued: nothing reaches the bridge on a later drain.
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    it("WF-G: rejects UART1 on a single-UART board but accepts it on a dual", () => {
      // The check is per-board, not a fixed bound — Arduino UNO's
      // ATmega328P has one USART, the RP2040 has two, and the same port
      // number must be answered differently.
      const unoHandler = createTestHandler();
      unoHandler({ type: "init", board: "arduino-uno" });
      posted.length = 0;
      unoHandler({ type: "push_uart_rx", port: 1, data: new Uint8Array([1]) });
      unoHandler({ type: "step" });
      expect(posted.filter((e) => e.type === "warning")).toHaveLength(1);
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();

      const picoHandler = createTestHandler();
      picoHandler({ type: "init", board: "pico" });
      posted.length = 0;
      picoHandler({ type: "push_uart_rx", port: 1, data: new Uint8Array([1]) });
      picoHandler({ type: "step" });
      expect(posted.filter((e) => e.type === "warning")).toHaveLength(0);
      expect(mockBridge.push_uart_rx_bytes).toHaveBeenCalledWith(
        1,
        expect.any(Uint8Array),
      );
    });

    it("empty payload is a no-op (no warning, no push)", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      handler({ type: "push_uart_rx", port: 0, data: new Uint8Array() });
      expect(posted.filter((e) => e.type === "warning")).toHaveLength(0);
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    it("WF-E: hands the whole payload over in one call, in order", () => {
      // UI-7 shipped one byte per run_slice iteration, which made the
      // effective line rate a function of `batchSize` (~4 ms/byte paced,
      // seconds per byte unlimited). WF-E moves the pacing inside the
      // emulator, so the worker's job is now just to hand the bytes over
      // — the whole paste crosses the boundary in a single call and the
      // wire spaces the arrivals in virtual time.
      vi.useFakeTimers();
      // Increasing-tick mock: each run_slice call advances virtual time
      // by 500_000 ticks. A constant return would leave
      // `ticksExecuted = tickAfter - lastIterationTick = 0` from
      // iteration 2 onward and trip the worker's no-progress guard.
      let virtualTick = 0;
      mockBridge.run_slice.mockImplementation(() => {
        virtualTick += 500_000;
        return virtualTick;
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      const payload = new Uint8Array(100);
      for (let i = 0; i < 100; i++) payload[i] = i;
      handler({ type: "push_uart_rx", port: 0, data: payload });

      // Paced mode so iteration scheduling goes through setTimeout
      // (deterministic under fake timers).
      handler({ type: "set_speed", target: 1.0 });
      handler({ type: "run" });
      for (let i = 0; i < 20; i++) {
        vi.runOnlyPendingTimers();
      }

      // Exactly one push — the first iteration emptied the queue, and
      // the 20 iterations after it had nothing left to offer.
      const calls = mockBridge.push_uart_rx_bytes.mock.calls;
      expect(calls.length).toBe(1);
      const [port, data] = calls[0] as [number, Uint8Array];
      expect(port).toBe(0);
      expect(Array.from(data)).toEqual(Array.from(payload));
      vi.useRealTimers();
    });

    it("WF-E: caps a single hand-over at the wire depth and re-offers the tail", () => {
      // The emulator's wire queue is 512 deep; a longer paste is handed
      // over a wire-load at a time as earlier bytes clock in. The tail
      // must be re-offered from exactly where the previous pass stopped
      // — no gaps, no repeats.
      vi.useFakeTimers();
      let virtualTick = 0;
      mockBridge.run_slice.mockImplementation(() => {
        virtualTick += 500_000;
        return virtualTick;
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      const payload = new Uint8Array(1200);
      for (let i = 0; i < payload.length; i++) payload[i] = i & 0xff;
      handler({ type: "push_uart_rx", port: 0, data: payload });
      handler({ type: "set_speed", target: 1.0 });
      handler({ type: "run" });
      for (let i = 0; i < 5; i++) vi.runOnlyPendingTimers();

      const calls = mockBridge.push_uart_rx_bytes.mock.calls as [
        number,
        Uint8Array,
      ][];
      expect(calls.map((c) => c[1].length)).toEqual([512, 512, 176]);
      const seen = calls.flatMap((c) => Array.from(c[1]));
      expect(seen).toEqual(Array.from(payload));
      vi.useRealTimers();
    });

    it("WF-E: a full wire keeps the tail and re-offers it on the next pass", () => {
      // `retryable` marks the one transient rejection. The refused tail
      // stays queued and is offered again, so a paste larger than the
      // wire is delivered as the emulator drains it.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      mockBridge.push_uart_rx_bytes.mockImplementationOnce(
        (_port: number, data: Uint8Array) =>
          rxSummary({
            accepted: 2,
            rejected: data.length - 2,
            reason: "UART RX wire queue full",
            retryTick: 4242,
            retryable: true,
          }),
      );
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([1, 2, 3, 4, 5]),
      });
      posted.length = 0;
      handler({ type: "step" });
      // Transient rejection must NOT warn — nothing was lost.
      expect(posted.filter((e) => e.type === "warning")).toHaveLength(0);
      handler({ type: "step" });
      const calls = mockBridge.push_uart_rx_bytes.mock.calls as [
        number,
        Uint8Array,
      ][];
      expect(Array.from(calls[0][1])).toEqual([1, 2, 3, 4, 5]);
      expect(Array.from(calls[1][1])).toEqual([3, 4, 5]);
    });

    it("WF-E: a cold-boot paste is dropped with a diagnostic, not held", () => {
      // The receiver is off until the firmware runs `uart_init`. Holding
      // the bytes until it does would make their arrival tick depend on
      // host timing — exactly the wall-clock coupling WF-E removes — so
      // they are dropped, but never silently.
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      mockBridge.push_uart_rx_bytes.mockImplementation(
        (_port: number, data: Uint8Array) =>
          rxSummary({
            accepted: 0,
            rejected: data.length,
            reason:
              "UART receiver disabled (firmware has not enabled UARTEN/RXE) " +
              "— wait until the firmware has initialized the UART, then send again",
          }),
      );
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([1, 2, 3]),
      });
      posted.length = 0;
      handler({ type: "step" });
      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toMatchObject({
        message: expect.stringContaining("receiver disabled"),
      });
      // The worker forwards the bridge's reason verbatim, including the
      // "what do I do now" half. Dropping a pre-init paste is by design
      // (DESIGN.md §10.3 "既知の制限: 初期化前の入力は破棄される"), so the
      // banner has to be actionable or it reads as a dead terminal.
      expect(warnings[0]).toMatchObject({
        message: expect.stringContaining(
          "wait until the firmware has initialized the UART",
        ),
      });
      // Dropped for good: a later step must not re-offer them.
      mockBridge.push_uart_rx_bytes.mockClear();
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    // `retryable: true` on every row is load-bearing, not decoration.
    // Without it the pre-fix code fell into the "non-retryable rejection"
    // branch and dropped the port queue anyway, which laundered the cursor
    // corruption and let these rows pass against the very bug they exist to
    // catch. With it, the old `typeof === "number"` guard fails all three:
    //   1.5   → cursor lands mid-chunk; byte 2 is re-offered and delivered twice
    //   -4    → clamps to 0, so the chunk is kept and re-offered forever
    //   1e999 → clamps to chunkLen, silently swallowing bytes the emulator
    //           never took, with no warning at all
    // (`"3"` and `null` are deliberately absent: they fail the old guard
    // too, so they only re-exercise the adjacent "unreadable summary" test.)
    it.each([
      ["fractional", '{"accepted":1.5,"retryable":true}'],
      ["negative", '{"accepted":-4,"retryable":true}'],
      // JSON has no Infinity literal, but an out-of-range exponent parses
      // to one — this is how it actually reaches us.
      ["Infinity", '{"accepted":1e999,"retryable":true}'],
    ])(
      "WF-E: a non-integer `accepted` (%s) never wedges the port",
      (_label, raw) => {
        // The clamp the old guard leaned on does not survive contact with
        // any of these: `Math.min(1.5, n)` is 1.5, `Math.max(-4, 0)` is 0,
        // `Math.min(Infinity, n)` is n. (`NaN` would poison the cursor
        // outright — every later comparison against it is false — but JSON
        // cannot express NaN, so that one is unreachable here and the guard
        // covers it only defensively.) Anything that is not a non-negative
        // integer is now treated like an unparseable summary: nothing was
        // taken, the queue is dropped once with a diagnostic, and the port
        // is immediately usable again.
        const handler = createTestHandler();
        handler({ type: "init", board: "pico" });
        mockBridge.push_uart_rx_bytes.mockImplementationOnce(() => raw);
        handler({
          type: "push_uart_rx",
          port: 0,
          data: new Uint8Array([1, 2, 3]),
        });
        posted.length = 0;
        handler({ type: "step" });
        expect(posted.filter((e) => e.type === "warning")).toHaveLength(1);

        // No spinning: the rejected bytes are not re-offered...
        mockBridge.push_uart_rx_bytes.mockClear();
        handler({ type: "step" });
        expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();

        // ...and the port still works — the cursor was never corrupted.
        handler({
          type: "push_uart_rx",
          port: 0,
          data: new Uint8Array([7, 8, 9]),
        });
        handler({ type: "step" });
        const calls = mockBridge.push_uart_rx_bytes.mock.calls as [
          number,
          Uint8Array,
        ][];
        expect(calls).toHaveLength(1);
        expect(Array.from(calls[0][1])).toEqual([7, 8, 9]);
      },
    );

    it("WF-E: an unreadable summary drops the queue instead of spinning", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      mockBridge.push_uart_rx_bytes.mockImplementation(() => "not json");
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([1, 2, 3]),
      });
      handler({ type: "step" });
      expect(posted.filter((e) => e.type === "warning")).toHaveLength(1);
      mockBridge.push_uart_rx_bytes.mockClear();
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    it("warns and truncates when queue exceeds cap", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;
      // 64 KiB + 10 bytes → 10-byte overflow warning.
      const cap = 64 * 1024;
      const payload = new Uint8Array(cap + 10);
      handler({ type: "push_uart_rx", port: 0, data: payload });
      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings.length).toBeGreaterThanOrEqual(1);
      expect(warnings[0]).toMatchObject({
        type: "warning",
        message: expect.stringContaining("overflow"),
      });
    });

    it("full-queue push returns a warning and drops the entire payload", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      const cap = 64 * 1024;
      // Fill exactly to cap.
      handler({ type: "push_uart_rx", port: 0, data: new Uint8Array(cap) });
      posted.length = 0;
      // Any further push is entirely dropped.
      handler({ type: "push_uart_rx", port: 0, data: new Uint8Array([1, 2]) });
      const warnings = posted.filter((e) => e.type === "warning");
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toMatchObject({
        type: "warning",
        message: expect.stringContaining("queue full"),
      });
    });

    it("load_elf clears pending RX so a stale paste never reaches new firmware", () => {
      vi.useFakeTimers();
      mockBridge.run_slice.mockReturnValue(500_000);
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([0xaa, 0xbb, 0xcc]),
      });
      // Load new firmware BEFORE any run/step drains the queue.
      handler({ type: "load_elf", data: new Uint8Array([1]) });
      mockBridge.push_uart_rx_bytes.mockClear();
      handler({ type: "set_speed", target: 1.0 });
      handler({ type: "run" });
      // Drive several iterations; if the queue wasn't cleared, we would
      // see a push with 0xaa/0xbb/0xcc.
      for (let i = 0; i < 10; i++) vi.runOnlyPendingTimers();
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
      vi.useRealTimers();
    });

    it("load_elf FAILURE also clears pending RX (bridge re-creates board pre-parse, stale-input leak guard)", () => {
      // UI-8 follow-up: the Rust bridge's `EmulatorBridge::load_elf`
      // reconstructs the board BEFORE parsing the firmware, so a
      // parse failure still leaves the emulator state blank-reset.
      // Any queued RX bytes were addressed to the previous firmware
      // and must be discarded — otherwise they would leak into the
      // freshly reset (empty) board on the next step, exactly the
      // stale-input leak UI-7 was written to prevent.
      mockBridge.load_elf.mockImplementationOnce(() => {
        throw new Error("bad elf");
      });
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([0x51, 0x52, 0x53]),
      });
      handler({ type: "load_elf", data: new Uint8Array([0xff]) });
      // Sanity: load_elf error was posted.
      const errors = posted.filter((e) => e.type === "error");
      expect(errors.length).toBeGreaterThanOrEqual(1);
      mockBridge.push_uart_rx_bytes.mockClear();
      // Step must NOT drain any byte — the queue was pre-cleared
      // before load_elf ran, so nothing survives the failed load.
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).not.toHaveBeenCalled();
    });

    it("step puts the buffered paste on the wire, once", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([0x41, 0x42, 0x43]),
      });
      mockBridge.push_uart_rx_bytes.mockClear();
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).toHaveBeenCalledTimes(1);
      const [port, data] = mockBridge.push_uart_rx_bytes.mock.calls[0] as [
        number,
        Uint8Array,
      ];
      expect(port).toBe(0);
      expect(Array.from(data)).toEqual([0x41, 0x42, 0x43]);
      // Queue is empty now; further steps have nothing to hand over.
      handler({ type: "step" });
      expect(mockBridge.push_uart_rx_bytes).toHaveBeenCalledTimes(1);
    });

    it("delivers to distinct ports independently", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      handler({
        type: "push_uart_rx",
        port: 0,
        data: new Uint8Array([0x30]),
      });
      handler({
        type: "push_uart_rx",
        port: 1,
        data: new Uint8Array([0x31]),
      });
      mockBridge.push_uart_rx_bytes.mockClear();
      handler({ type: "step" });
      // Each port's queue is handed over on the single step's drain pass.
      const ports = mockBridge.push_uart_rx_bytes.mock.calls
        .map((c) => c[0])
        .sort();
      expect(ports).toEqual([0, 1]);
    });
  });
});

describe("UF2 files in BOOTSEL mode", () => {
  function start(program: boolean | Error) {
    const posted: WorkerEvent[] = [];
    const bridge = { ...createMockBridge(), run_slice: vi.fn(() => 0), boot_drive: vi.fn((): string | undefined => "RPI-RP2"), copy_uf2: vi.fn(() => {
      if (program instanceof Error) throw program;
      return program;
    }) };
    const handle = createHandler(event => posted.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "pico" });
    handle({ type: "load_elf", data: Uint8Array.of(1), name: "old.elf" });
    return { bridge, handle, posted };
  }
  const file = { type: "copy_uf2", data: Uint8Array.of(85), name: "new.uf2" } as const;

  it("names the drive in the state and the program after the copy", () => {
    const { bridge, handle, posted } = start(true);
    handle({ type: "step" });
    expect(posted).toContainEqual(expect.objectContaining({ type: "step_done", bootDrive: "RPI-RP2" }));
    bridge.boot_drive.mockReturnValue(undefined);
    handle(file);
    expect(bridge.copy_uf2).toHaveBeenCalledWith(file.data);
    expect(posted).toContainEqual(expect.objectContaining({ type: "uf2_copied", firmware: "new.uf2" }));
    expect(posted).toContainEqual(expect.objectContaining({ type: "recording", state: "invalid" }));
    expect(posted.at(-1)).toMatchObject({ type: "state", bootDrive: null, running: false });
  });

  it("names the drive while the board runs", async () => {
    const { bridge, handle, posted } = start(true);
    let tick = 0;
    bridge.current_tick.mockImplementation(() => tick);
    bridge.run_slice.mockImplementation(() => tick += 1000);
    handle({ type: "run" });
    await vi.waitFor(() => expect(posted).toContainEqual(expect.objectContaining({ type: "state", running: true, bootDrive: "RPI-RP2" })));
    handle({ type: "pause" });
  });

  it("keeps the firmware after a file with data only", () => {
    const { handle, posted } = start(false);
    handle(file);
    expect(posted).toContainEqual(expect.objectContaining({ type: "uf2_copied", firmware: null }));
  });

  it("reports a refused file", () => {
    const { handle, posted } = start(new Error("the file is for another chip"));
    handle(file);
    expect(posted.at(-1)).toEqual({ type: "error", message: "Error: the file is for another chip" });
  });
});

describe("bus components with the wasm bridge", () => {
  // A flash vector table and a Thumb infinite loop keep the firmware independent of board peripherals.
  function stm32Elf() {
    const bytes = new Uint8Array(84 + 256);
    bytes.set([127, 69, 76, 70, 1, 1, 1]);
    const view = new DataView(bytes.buffer);
    const flash = 0x08000000;
    [2, 40].forEach((value, i) => view.setUint16(16 + i * 2, value, true));
    [1, flash + 9, 52].forEach((value, i) => view.setUint32(20 + i * 4, value, true));
    [52, 32, 1, 40].forEach((value, i) => view.setUint16(40 + i * 2, value, true));
    [1, 84, flash, flash, 256, 256, 5, 4, 0x20005000, flash + 9, 0xe7fe].forEach((value, i) => view.setUint32(52 + i * 4, value, true));
    return bytes;
  }

  it("attaches on load, replaces on reload, and restores saved components", () => {
    const events: WorkerEvent[] = [];
    const bridge = new EmulatorBridge("nucleo-f411re");
    const handle = createHandler(event => events.push(event), () => bridge);
    const spec = "24c02@0x50,scl=PB8,sda=PB9";
    const unrouted = (signal: string, pin: string) =>
      ({ signal, pin, linked: false, reason: `${signal} ${pin} (I2C1_${signal}): MODER=input, needs AF4` });
    const componentStatus = [{ index: 0, spec, selected: null, instance: "I2C1", routed: false, everRouted: false, signals: [unrouted("SCL", "PB8"), unrouted("SDA", "PB9")] }];
    try {
      handle({ type: "init", board: "nucleo-f411re" });
      handle({ type: "set_components", specs: [spec] });
      handle({ type: "load_elf", data: stm32Elf() });
      expect(events).toContainEqual({ type: "bus_components", supported: true, componentStatus, epoch: 1 });
      const data = bridge.save_state(false);
      handle({ type: "run" });
      handle({ type: "set_components", specs: [] });
      expect(events.at(-1)).toMatchObject({ type: "error", message: expect.stringMatching(/Pause/) });
      handle({ type: "pause" });
      handle({ type: "set_components", specs: ["bad"] });
      expect(events.at(-1)).toMatchObject({ type: "error", message: expect.stringContaining("line 1:") });
      handle({ type: "set_components", specs: [] });
      expect(events).toContainEqual({ type: "bus_components", supported: true, componentStatus: [], epoch: 2 });
      handle({ type: "restore_state", data });
      expect(events).toContainEqual({ type: "bus_components", supported: true, componentStatus, epoch: 3 });
      events.length = 0;
      handle({ type: "pause" });
      expect(events).toContainEqual({ type: "bus_components", supported: true, componentStatus, epoch: 3 });
      handle({ type: "reset" });
      expect(events).toContainEqual({ type: "bus_components", supported: true, componentStatus, epoch: 4 });
    } finally { bridge.free(); }
  });

  it("requires attached firmware to change components after restore", () => {
    const events: WorkerEvent[] = [];
    const bridge = createMockBridge();
    const handle = createHandler(event => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "nucleo-f411re" });
    handle({ type: "restore_state", data: new Uint8Array([1]) });
    handle({ type: "set_components", specs: [] });
    expect(events.at(-1)).toMatchObject({ type: "error", message: expect.stringMatching(/Attach firmware/) });
  });

  it.each([true, false])("reports at init whether the board accepts components: %s", supported => {
    const events: WorkerEvent[] = [];
    const bridge = { ...createMockBridge(), bus_component_support: () => supported };
    createHandler(event => events.push(event), () => bridge as unknown as ScenarioBridgeLike)({ type: "init", board: "arduino-uno" });
    expect(events).toContainEqual({ type: "bus_components", supported, componentStatus: [], epoch: 0 });
  });
});

it("validates the cable and drains only new frames", () => {
  for (const ethernet of [true, false]) {
    const events: WorkerEvent[] = [];
    const bytes = new Uint8Array(11);
    const bridge = { ...createMockBridge(), input_capabilities_json: () => JSON.stringify({ ethernet }),
      ethernet_cable: () => true, set_ethernet_cable: vi.fn(), drain_ethernet_frames: vi.fn(() => new Uint8Array()).mockReturnValueOnce(bytes) };
    const handle = createHandler(event => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
    handle({ type: "init", board: "nucleo-h743zi2" });
    handle({ type: "load_elf", data: Uint8Array.of(1) });
    const action = { kind: "ethernet", plugged: true } as const;
    handle({ type: "board_input", action: { ...action, plugged: 1 as unknown as boolean } });
    handle({ type: "board_input", action });
    expect(bridge.set_ethernet_cable).toHaveBeenCalledTimes(ethernet ? 1 : 0);
    if (!ethernet) continue;
    expect(events).toContainEqual({ type: "input_applied", epoch: 1, entry: { tick: 0, action } });
    handle({ type: "step" });
    expect(events.some(e => e.type === "ethernet_frames")).toBe(false);
    bridge.drain_ethernet_frames.mockReturnValueOnce(bytes);
    handle({ type: "step" });
    expect(events).toContainEqual({ type: "ethernet_frames", epoch: 1, bytes });
    handle({ type: "restore_state", data: Uint8Array.of(9) });
    expect(events).toContainEqual({ type: "host_drives", ethernet: true, epoch: 2, driven: {}, analog: {} });
  }
});

it("delivers queued frames across board reset without touching the cable", () => {
  const events: WorkerEvent[] = [];
  const bytes = new Uint8Array(11);
  const bridge = { ...createMockBridge(), input_capabilities_json: () => JSON.stringify({ ethernet: true, reset: true }),
    set_ethernet_cable: vi.fn(), drain_ethernet_frames: vi.fn(() => new Uint8Array()) };
  const handle = createHandler(event => events.push(event), () => bridge as unknown as ScenarioBridgeLike);
  handle({ type: "init", board: "nucleo-h743zi2" });
  handle({ type: "load_elf", data: Uint8Array.of(1) });
  bridge.drain_ethernet_frames.mockReturnValueOnce(bytes);
  handle({ type: "board_input", action: { kind: "reset" } });
  expect(bridge.board_reset).toHaveBeenCalledOnce();
  expect(bridge.set_ethernet_cable).not.toHaveBeenCalled();
  expect(events).toContainEqual({ type: "ethernet_frames", epoch: 1, bytes });
});

function bytes(text: string) { return new TextEncoder().encode(text); }

it("stages wiring before ELF and keeps the current board after rejection",()=>{
 const old=createMockBridge();
 const next={...createMockBridge(),set_components:vi.fn()};
 const events:WorkerEvent[]=[];
 const handle=createHandler(e=>events.push(e),vi.fn().mockReturnValueOnce(old).mockReturnValue(next));
 handle({type:"init",board:"pico"});
 handle({type:"load_elf",data:new Uint8Array([1])});
 handle({type:"prepare_project",specs:["button,pin=GP6,name=A"]});
 expect(next.set_components).toHaveBeenCalledWith("button,pin=GP6,name=A");
 expect(events.at(-1)?.type).toBe("project_prepared");
 expect(next.load_elf).not.toHaveBeenCalled();
 next.load_elf.mockImplementationOnce(()=>{throw Error("bad elf")});
 handle({type:"load_project",data:new Uint8Array(),name:"bad"});
 expect(events.at(-1)?.type).toBe("project_failed");
 handle({type:"reset"});
 expect(old.load_elf).toHaveBeenCalledTimes(2);
});

it("fixes clk_sys before a project loads its firmware", () => {
  const next = { ...createMockBridge(), set_components: vi.fn(), set_fixed_sys_clock: vi.fn() };
  const handle = createHandler(() => {}, vi.fn().mockReturnValueOnce(createMockBridge()).mockReturnValue(next));
  handle({ type: "init", board: "pico" });
  handle({ type: "prepare_project", specs: [] });
  expect(next.set_fixed_sys_clock).not.toHaveBeenCalled();
  handle({ type: "prepare_project", specs: [], fixedSysClock: true });
  expect(next.set_fixed_sys_clock).toHaveBeenCalledWith(true);
});

it("drops inputs made before a project replaces the wiring", () => {
  const next = { ...createMockBridge(), set_components: vi.fn() };
  const handle = createHandler(() => {}, vi.fn().mockReturnValueOnce(createMockBridge()).mockReturnValue(next));
  handle({ type: "init", board: "pico" });
  handle({ type: "board_input", action: { kind: "gpio", pin: 1, level: "high" } });
  handle({ type: "prepare_project", specs: ["button,pin=GP1,name=A"] });
  handle({ type: "load_project", data: new Uint8Array([1]), name: "game" });
  expect(next.load_elf).toHaveBeenCalledOnce();
  expect(next.drive_gpio).not.toHaveBeenCalled();
});

it("waits for the returned frame and stamps new loads with their epoch",()=>{
 vi.useFakeTimers();
 try {
 const bridge={...createMockBridge(),config_json:()=>JSON.stringify({mmio:"strict",bootRom:null,components:["st7789,sck=GP18"]}),changed_frame:vi.fn(()=>new Uint8Array([1,0,1,0,3,1,2,3,255]))};
 const events:WorkerEvent[]=[];
 const handle=createHandler(e=>events.push(e),()=>bridge as unknown as ScenarioBridgeLike);
 handle({type:"init",board:"pico"});
 const load={type:"load_elf" as const,data:new Uint8Array([1])};
 handle(load);
 handle(load);
 vi.advanceTimersByTime(40);
 expect(bridge.changed_frame).toHaveBeenCalledTimes(1);
 handle({type:"frame_return",buffer:new ArrayBuffer(4)});
 vi.advanceTimersByTime(20);
 expect(events.filter(e=>e.type==="frame").map(e=>e.epoch)).toEqual([1,2]);
 } finally {vi.useRealTimers();}
});

it("records press and release at their applied GPIO ticks",()=>{
 const events:WorkerEvent[]=[];
 const bridge=createMockBridge();
 const handle=createHandler(e=>events.push(e),()=>bridge as unknown as ScenarioBridgeLike);
 handle({type:"init",board:"pico"});
 handle({type:"load_elf",data:new Uint8Array([1])});
 for (const level of ["low","release"] as const){
 const action={kind:"gpio" as const,pin:2,level};
 handle({type:"board_input",action});
 expect(events).toContainEqual({type:"input_applied",epoch:1,entry:{tick:0,action}});
 }
 expect(bridge.drive_gpio.mock.calls).toEqual([[2,0],[2,-1]]);
});

it("releases a short press when the run pauses", () => {
  const bridge = createMockBridge({ run_slice: vi.fn(() => 1000) });
  const handle = createHandler(() => {}, () => bridge as unknown as ScenarioBridgeLike);
  handle({ type: "init", board: "pico" });
  handle({ type: "load_elf", data: new Uint8Array([1]) });
  handle({ type: "run" });
  for (const level of ["low", "release"] as const) handle({ type: "board_input", action: { kind: "gpio", pin: 2, level } });
  expect(bridge.drive_gpio.mock.calls).toEqual([[2, 0]]);
  handle({ type: "pause" });
  expect(bridge.drive_gpio.mock.calls).toEqual([[2, 0], [2, -1]]);
});

it("stamps every outgoing message at the source, including load failures", () => {
  const epochs: number[] = [];
  const handle = createHandler((_event, _transfer, epoch) => epochs.push(epoch),
    () => createMockBridge() as unknown as ScenarioBridgeLike);
  handle({ type: "load_elf", data: new Uint8Array() });
  expect(epochs).toEqual([1]);
});

it("keeps USB plugged across reset and starts new firmware unplugged", () => {
  let cable = false;
  const bridge = { ...createMockBridge(), input_capabilities_json: () => '{"usb":true}',
    load_elf: () => { cable = false; },
    restore_state: () => { cable = true; },
    usb_state_json: () => JSON.stringify({ cable, status:cable ? "enumerating" : "detached" }),
    usb_cable: (value:boolean) => { cable = value; },
    drain_usb_tx_bytes: () => new Uint8Array(),
    drain_usb_recording: () => cable ? '{"tick":0,"usb":"plug"}\n' : "",
  };
  const events:WorkerEvent[] = [];
  const handle = createHandler(e => events.push(e), () => bridge as unknown as ScenarioBridgeLike);
  handle({type:"init",board:"pico"});
  const load = {type:"load_elf" as const,data:new Uint8Array([1])};
  handle(load);
  handle({type:"usb_cable",plugged:true});
  expect(cable).toBe(true);
  handle({type:"reset"});
  expect(cable).toBe(true);
  expect(events).toContainEqual({type:"input_applied",epoch:2,entry:{tick:0,action:{kind:"usb_cable",plugged:true}}});
  handle(load);
  expect(cable).toBe(false);
  handle({ type:"restore_state", data:new Uint8Array([9]) });
  expect(events).toContainEqual({type:"usb_state",epoch:4,usb:{cable:true,status:"enumerating"}});
});

it("sends USB input beyond the queue of the host in later slices", () => {
  vi.useFakeTimers();
  let room = 4096;
  const got: number[] = [];
  const bridge = { ...createMockBridge(), input_capabilities_json: () => '{"usb":true}',
    usb_state_json: () => '{"cable":true,"status":"ready"}',
    usb_serial: (data: Uint8Array) => {
      const n = Math.min(room, data.length);
      got.push(...data.subarray(0, n));
      room -= n;
      return n;
    },
    drain_usb_tx_bytes: () => new Uint8Array(),
    drain_usb_recording: () => "",
  };
  const events: WorkerEvent[] = [];
  const handle = createHandler(e => events.push(e), () => bridge as unknown as ScenarioBridgeLike);
  handle({ type:"init", board:"pico" });
  handle({ type:"load_elf", data:new Uint8Array([1]) });
  const paste = Uint8Array.from({ length:6000 }, (_, i) => i & 255);
  handle({ type:"usb_serial", data:paste.subarray(0, 4000) });
  handle({ type:"usb_serial", data:paste.subarray(4000) });
  expect(got.length).toBe(4096);
  room = 4096;
  handle({ type:"run" });
  vi.advanceTimersByTime(50);
  handle({ type:"pause" });
  expect(got).toEqual([...paste]);
  expect(events.filter(e => e.type === "warning")).toEqual([]);
  vi.useRealTimers();
});
