import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { WorkerEvent } from "./protocol";

// Mock EmulatorBridge
interface MockBridge {
  load_elf: ReturnType<typeof vi.fn>;
  step_one: ReturnType<typeof vi.fn>;
  step_batch: ReturnType<typeof vi.fn>;
  run_slice: ReturnType<typeof vi.fn>;
  is_halted: ReturnType<typeof vi.fn>;
  halt_reason: ReturnType<typeof vi.fn>;
  current_tick: ReturnType<typeof vi.fn>;
  drain_uart0_tx_string: ReturnType<typeof vi.fn>;
  poll_rtt: ReturnType<typeof vi.fn>;
  drain_rtt_string: ReturnType<typeof vi.fn>;
  has_rtt: ReturnType<typeof vi.fn>;
  has_defmt: ReturnType<typeof vi.fn>;
  is_rp2040: ReturnType<typeof vi.fn>;
  led_on: ReturnType<typeof vi.fn>;
  led_red_on: ReturnType<typeof vi.fn>;
  led_green_on: ReturnType<typeof vi.fn>;
  led_blue_on: ReturnType<typeof vi.fn>;
  sys_clk_hz: ReturnType<typeof vi.fn>;
  free: ReturnType<typeof vi.fn>;
  debug_summary: ReturnType<typeof vi.fn>;
}

function createMockBridge(overrides: Partial<MockBridge> = {}): MockBridge {
  return {
    load_elf: vi.fn(),
    step_one: vi.fn(() => true),
    step_batch: vi.fn((n: number) => n),
    run_slice: vi.fn(() => 0),
    is_halted: vi.fn(() => false),
    halt_reason: vi.fn(() => undefined as string | undefined),
    current_tick: vi.fn(() => 0),
    drain_uart0_tx_string: vi.fn(() => ""),
    poll_rtt: vi.fn(),
    drain_rtt_string: vi.fn(() => ""),
    has_rtt: vi.fn(() => false),
    has_defmt: vi.fn(() => false),
    is_rp2040: vi.fn(() => false),
    led_on: vi.fn(() => undefined as boolean | undefined),
    led_red_on: vi.fn(() => undefined as boolean | undefined),
    led_green_on: vi.fn(() => undefined as boolean | undefined),
    led_blue_on: vi.fn(() => undefined as boolean | undefined),
    sys_clk_hz: vi.fn(() => 125_000_000),
    free: vi.fn(),
    debug_summary: vi.fn(() => ""),
    ...overrides,
  };
}

// Import the handler factory (to be implemented)
// The worker exports a createHandler function for testability
import { createHandler } from "./emulator.worker";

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

  describe("init command", () => {
    it("creates an emulator and posts init_done", () => {
      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });

      expect(mockCreateEmulator).toHaveBeenCalledWith("pico");
      expect(posted).toContainEqual({
        type: "init_done",
        sysClkHz: 125_000_000,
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
      expect(posted).toContainEqual({ type: "load_done" });
      // Should also send initial state after load
      expect(posted).toContainEqual(
        expect.objectContaining({ type: "state", running: false }),
      );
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
      expect(posted).toContainEqual({
        type: "step_done",
        tick: 42,
        ledOn: true,
        halted: false,
        haltReason: undefined,
      });
    });

    it("drains UART on step and posts uart event", () => {
      mockBridge.drain_uart0_tx_string.mockReturnValue("hello");

      const handler = createTestHandler();
      handler({ type: "init", board: "pico" });
      posted.length = 0;

      handler({ type: "step" });

      expect(posted).toContainEqual({ type: "uart", data: "hello" });
    });

    it("does not post uart event when empty", () => {
      mockBridge.drain_uart0_tx_string.mockReturnValue("");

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
      mockBridge.drain_uart0_tx_string.mockReturnValue("final output");

      const handler = createTestHandler();
      initAndLoad(handler);

      handler({ type: "run" });

      expect(posted).toContainEqual({ type: "uart", data: "final output" });
    });
  });
});
