import { renderHook, act } from "@testing-library/react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import type { WorkerEvent } from "../worker/protocol";
import type { Board } from "../wasm";
import { MAX_UART_PORTS } from "../boards";
import { exportBlockReason } from "../recording/log";
import { useSampleLoader } from "./useSampleLoader";
const emptyInputs = { gpioDriveLo: 0, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: false };

// Mock the Worker constructor
let mockWorker: {
  postMessage: ReturnType<typeof vi.fn>;
  terminate: ReturnType<typeof vi.fn>;
  onmessage: ((e: MessageEvent<WorkerEvent>) => void) | null;
};

vi.mock("../worker/emulator.worker?worker", () => {
  return {
    default: class FakeWorker {
      postMessage: ReturnType<typeof vi.fn>;
      terminate: ReturnType<typeof vi.fn>;
      onmessage: ((e: MessageEvent<WorkerEvent>) => void) | null;
      constructor() {
        this.postMessage = vi.fn();
        this.terminate = vi.fn();
        this.onmessage = null;
        // eslint-disable-next-line @typescript-eslint/no-this-alias
        mockWorker = this;
      }
    },
  };
});

import { useBootSettings } from "./useBootSettings";
import { useEmulatorWorker } from "./useEmulatorWorker";

function simulateEvent(event: WorkerEvent) {
  act(() => {
    mockWorker.onmessage?.(new MessageEvent("message", { data: event }));
  });
}

import { useApplySharedState } from "./useApplySharedState";
import type { SharedState } from "../share/link";

describe("useEmulatorWorker", () => {
  it("takes a UF2 file copied in BOOTSEL mode as the firmware", async () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    act(() => result.current.loadElf(new Uint8Array([1]), "old.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    const state = { type: "state", tick: 1, ledOn: false, halted: false, haltReason: undefined, running: true, speed: undefined, targetSpeed: 1 } as const;
    simulateEvent({ ...state, bootDrive: "RPI-RP2" });
    expect(result.current.bootDrive).toBe("RPI-RP2");
    for (const [name, firmware] of [["settings.uf2", null], ["new.uf2", "new.uf2"]] as const) {
      let program: Promise<boolean> | undefined;
      const data = new Uint8Array([85]);
      act(() => { program = result.current.copyUf2(data, name); });
      expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "copy_uf2", data, name });
      simulateEvent({ type: "uf2_copied", epoch: 1, firmware, rtt: false });
      await expect(program).resolves.toBe(firmware !== null);
      expect(result.current.fileName).toBe(firmware ?? "old.elf");
      expect(result.current.warning).toMatch(/no program/);
    }
    let refused: Promise<boolean> | undefined;
    act(() => { refused = result.current.copyUf2(new Uint8Array([85]), "bad.uf2"); });
    simulateEvent({ type: "error", message: "the file is for another chip" });
    await expect(refused).resolves.toBe(false);
    expect(result.current.error).toBe("the file is for another chip");
    simulateEvent(state);
    expect(result.current.bootDrive).toBeNull();
    let overtaken: Promise<boolean> | undefined;
    act(() => { overtaken = result.current.copyUf2(new Uint8Array([85]), "late.uf2"); });
    act(() => result.current.loadElf(new Uint8Array([1]), "other.elf"));
    await expect(overtaken).resolves.toBe(false);
    simulateEvent({ type: "uf2_copied", epoch: 1, firmware: "late.uf2", rtt: false });
    expect(result.current.fileName).not.toBe("late.uf2");
  });

  it.each([
    ["firmware", 2], ["Reset", 2], ["Load state", 2],
    ["scenario start", 2], ["scenario stop", 2], ["board", 0],
    ["shared settings", 1], ["shared ELF", 2], ["shared state", 2],
  ] as const)("%s leaves terminal epoch %i", async (operation, expected) => {
    const bytes = new Uint8Array([1]);
    const { result, rerender } = renderHook(({ board, share }: { board: Board; share?: SharedState }) => {
      const emu = useEmulatorWorker(board);
      useApplySharedState(share, emu, { loadFile: (data,name) => emu.loadElf(data,name), loadSampleById: async () => false });
      return emu;
    }, { initialProps: { board: "pico" } as { board: Board; share?: SharedState } });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    act(() => result.current.loadElf(bytes));
    simulateEvent({ type: "load_done", rtt: false });
    const start = () => {
      act(() => result.current.runScenario("", { seed: "0" }));
      simulateEvent({ type: "scenario_started", epoch: 2 });
    };
    if (operation === "scenario stop") start();
    simulateEvent({ type: "uart", port: 0, data: encoded("old"), epoch: result.current.terminals.uart[0].snapshot().epoch });
    const apply = (fields: Partial<SharedState>) =>
      rerender({ board: "pico", share: { board: "pico", v: 2, ...fields } });
    switch (operation) {
      case "firmware": act(() => result.current.loadElf(bytes)); break;
      case "Reset": act(() => result.current.reset()); break;
      case "board": rerender({ board: "pico2" }); break;
      case "scenario start": start(); break;
      case "scenario stop":
        act(() => result.current.stopScenario());
        simulateEvent({ type: "scenario_stopped", epoch: 2, tick: 10 });
        break;
      case "shared settings": apply({ speed: "unlimited" }); break;
      case "shared ELF": apply({ elf: { bytes, name: "a.elf" } }); break;
      case "shared state":
      case "Load state":
        if (operation === "shared state") apply({ state: bytes });
        else act(() => { void result.current.restoreState(bytes); });
        expect(mockWorker.postMessage).toHaveBeenLastCalledWith(expect.objectContaining({ type: "restore_state" }));
        expect(result.current.terminals.uart[0].text()).toBe("old");
        await act(async () => simulateEvent({ type: "state_restored", epoch: 2, tick: 42, firmware: null, rtt: null }));
    }
    const { uart, rtt, defmt } = result.current.terminals;
    for (const port of [...uart, rtt, defmt]) expect(port.snapshot().epoch).toBe(expected);
    expect(uart[0].text()).toBe(["shared settings", "scenario stop"].includes(operation) ? "old" : "");
  });


  it("replays tab settings only to a matching SoC on init and reflects boot events", () => {
    const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
    const bytes = new Uint8Array([7]);
    const session = { speed: 1, setSpeed: vi.fn(), components: [], mmio: "lenient" as const, rom: { bytes, info }, apply: vi.fn() };
    const { result, rerender } = renderHook(({ board }: { board: Board }) => useEmulatorWorker(board, session), { initialProps: { board: "pico" as Board } });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "set_mmio_policy", policy: "lenient" });
    expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "set_boot_rom", data: bytes });
    simulateEvent({ type: "boot_config", epoch: 0, config: { mmio: "lenient", components: [], bootRom: info }, live: { mode: "direct", mmio: "strict" } });
    expect(result.current.bootConfig.bootRom?.sha256).toBe(info.sha256);
    rerender({ board: "pico2" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).not.toHaveBeenCalledWith({ type: "set_boot_rom", data: bytes });
    expect(result.current.bootNotice).toMatch(/not applied/);
  });
  it("keeps a GPIO drive pending until its matching acknowledgment or rejection", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: emptyInputs });
    act(() => result.current.sendBoardInput({ kind: "gpio", pin: 3, level: "high" }));
    expect(result.current.pendingDrives.get(3)).toBe("high");
    act(() => result.current.sendBoardInput({ kind: "gpio", pin: 3, level: "high" }));
    expect(mockWorker.postMessage.mock.calls.filter(([cmd]) => cmd.type === "board_input")).toHaveLength(1);
    simulateEvent({ type: "input_applied", epoch: 0, entry: { tick: 2, action: { kind: "gpio", pin: 3, level: "high" } } });
    expect(result.current.pendingDrives.size).toBe(0);
    act(() => result.current.sendBoardInput({ kind: "gpio", pin: 3, level: "low" }));
    simulateEvent({ type: "warning", epoch: 0, message: "board_input: unsupported" });
    expect(result.current.pendingDrives.size).toBe(0);
  });
  it("records ADC acknowledgments and scenario host levels", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: { ...emptyInputs, adcChannels: 1 } });
    act(() => result.current.sendBoardInput({ kind: "adc", channel: 0, millivolts: 1650 }));
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "board_input", action: { kind: "adc", channel: 0, millivolts: 1650 } });
    simulateEvent({ type: "recording", epoch: 0, state: "fresh" });
    simulateEvent({ type: "input_applied", epoch: 0, entry: { tick: 3, action: { kind: "adc", channel: 0, millivolts: 1650 } } });
    expect(result.current.recording.analog[0]).toBe(1650);
    simulateEvent({ type: "host_drives", ethernet: false, epoch: 0, driven: {}, analog: { 0: 3300 } });
    expect(result.current.recording.analog[0]).toBe(3300);
  });
  it("tracks recording acknowledgments and filters stale epochs", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: { gpioDriveLo: 1, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 1, ethernet: false, reset: true } });
    expect(result.current.inputCaps?.reset).toBe(true);
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "recording", epoch: 1, state: "fresh" });
    simulateEvent({ type: "input_applied", epoch: 0, entry: { tick: 0, action: { kind: "reset" } } });
    expect(result.current.recording.entries).toHaveLength(0);
    simulateEvent({ type: "input_applied", epoch: 1, entry: { tick: 3, action: { kind: "reset" } } });
    expect(result.current.recording.entries).toHaveLength(1);
    simulateEvent({ type: "recording", epoch: 1, state: "invalid", reason: "scenario ran" });
    expect(result.current.recording.status).toBe("invalid");
    act(() => result.current.sendBoardInput({ kind: "reset" }));
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "board_input", action: { kind: "reset" } });
  });

  it("clears recording and capabilities on a board switch", () => {
    const { result, rerender } = renderHook(({ board }: { board: Board }) => useEmulatorWorker(board), { initialProps: { board: "pico" as Board } });
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: { ...emptyInputs, reset: true } });
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "recording", epoch: 1, state: "fresh" });
    expect(result.current.recording.status).toBe("recording");
    rerender({ board: "arduino-uno" });
    expect(result.current.recording.status).toBe("idle");
    expect(result.current.inputCaps).toBeUndefined();
  });
  it("tracks scenario events by epoch and hard stops after an unanswered Stop", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("export default {}", { seed: "7" }));
    expect(result.current.scenario.status).toBe("loading-module");
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "scenario_run", source: "export default {}", seed: "7" });
    simulateEvent({ type: "scenario_started", epoch: 2 });
    expect(result.current.uiState).toBe("scenario-running");
    simulateEvent({ type: "scenario_done", epoch: 1, passed: true, tick: 99, outcome: {}, text: "old", log: [] });
    expect(result.current.scenario.status).toBe("running");
    act(() => result.current.stopScenario());
    const oldWorker = mockWorker;
    act(() => vi.advanceTimersByTime(2000));
    expect(oldWorker.terminate).toHaveBeenCalled();
    expect(result.current.scenario.status).toBe("error");
    expect(result.current.scenario.error).toMatch(/state was reset/);
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "load_elf", data: new Uint8Array([1]), name: "good.elf" });
  });

  it("surfaces a failed recovery reload as a load error", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 2 });
    act(() => result.current.stopScenario());
    act(() => vi.advanceTimersByTime(2000));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    simulateEvent({ type: "error", message: "bad ELF" });
    expect(result.current.uiState).toBe("load-failed");
    expect(result.current.loadError).toMatch(/bad ELF/);
  });

  it("restarts the worker on scenario_fatal and reloads the last good firmware", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    const firmware = new Uint8Array([1]);
    act(() => result.current.loadElf(firmware, "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 2 });
    const oldWorker = mockWorker;
    simulateEvent({ type: "scenario_fatal", message: "RangeError: Maximum call stack size exceeded" });
    expect(oldWorker.terminate).toHaveBeenCalled();
    expect(mockWorker).not.toBe(oldWorker);
    expect(result.current.scenario).toMatchObject({ status: "error", error: "Scenario aborted: RangeError: Maximum call stack size exceeded; emulator state was reset." });
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "load_elf", data: firmware, name: "good.elf" });
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.loaded).toBe(true);
    expect(result.current.scenario.error).toBe("Scenario aborted: RangeError: Maximum call stack size exceeded; emulator state was reset.");
  });

  it("accepts initial and replay boot acknowledgments during scenario recovery", () => {
    const info = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
    const bytes = new Uint8Array([7]);
    const session = { speed: 1, setSpeed: vi.fn(), components: [], mmio: "lenient" as const, rom: { bytes, info }, apply: vi.fn() };
    const { result } = renderHook(() => useEmulatorWorker("pico", session));
    const strict = { type: "boot_config" as const, epoch: 0, config: { mmio: "strict" as const, components: [], bootRom: null }, live: { mode: "direct" as const, mmio: "strict" as const } };
    const lenient = { ...strict, config: { mmio: "lenient" as const, components: [], bootRom: null } };
    const withRom = { ...strict, config: { mmio: "lenient" as const, components: [], bootRom: info } };
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    simulateEvent(strict);
    simulateEvent(lenient);
    simulateEvent(withRom);
    const firmware = new Uint8Array([1]);
    act(() => result.current.loadElf(firmware, "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 2 });
    simulateEvent({ type: "scenario_fatal", message: "boom" });
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "load_elf", data: firmware, name: "good.elf" });
    simulateEvent(strict);
    simulateEvent(lenient);
    simulateEvent(withRom);
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({ ...withRom, epoch: 1 });
    expect(result.current.bootConfigReady).toBe(true);
    expect(result.current.bootConfig).toEqual(withRom.config);
  });

  it("drops stale boot config after normal replay completes", () => {
    const session = { speed: 1, setSpeed: vi.fn(), components: [], mmio: "lenient" as const, rom: null, apply: vi.fn() };
    const { result } = renderHook(() => useEmulatorWorker("pico", session));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    simulateEvent({ type: "boot_config", epoch: 0, config: { mmio: "strict", components: [], bootRom: null }, live: { mode: "direct", mmio: "strict" } });
    simulateEvent({ type: "boot_config", epoch: 0, config: { mmio: "lenient", components: [], bootRom: null }, live: { mode: "direct", mmio: "strict" } });
    expect(result.current.bootConfigReady).toBe(true);
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "boot_config", epoch: 0, config: { mmio: "strict", components: [], bootRom: null }, live: { mode: "direct", mmio: "strict" } });
    expect(result.current.bootConfig).toEqual({ mmio: "lenient", components: [], bootRom: null });
  });

  it("recovers a fatal scenario with the firmware a restore attached", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "old.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    const attached = new Uint8Array([7]);
    act(() => { void result.current.restoreState(new Uint8Array([9]), { name: "shared.elf", bytes: attached }); });
    simulateEvent({ type: "state_restored", epoch: 2, tick: 50, firmware: "shared.elf", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 3 });
    simulateEvent({ type: "scenario_fatal", message: "boom" });
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "load_elf", data: attached, name: "shared.elf" });
  });

  it("clears a finished scenario's result when firmware is loaded again", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "a.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 2 });
    simulateEvent({ type: "scenario_done", epoch: 2, passed: true, tick: 5, outcome: {}, text: "ok", log: [] });
    expect(result.current.scenario.status).toBe("done");
    act(() => result.current.loadElf(new Uint8Array([2]), "b.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.scenario.status).toBe("idle");
    expect(result.current.scenario.result).toBeNull();
  });

  it("does not hard stop after an acknowledged scenario Stop", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("", { seed: "0" }));
    simulateEvent({ type: "scenario_started", epoch: 2 });
    act(() => result.current.stopScenario());
    simulateEvent({ type: "scenario_stopped", epoch: 2, tick: 12 });
    act(() => vi.advanceTimersByTime(2100));
    expect(mockWorker.terminate).not.toHaveBeenCalled();
    expect(result.current.scenario.status).toBe("stopped");
    expect(result.current.tick).toBe(12);
  });

  it("keeps board types across UART epochs and accepts only the latest compile reply", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => {
      result.current.compileScenario("bad");
      result.current.requestScenarioTypes();
      result.current.reset();
    });
    const first = mockWorker.postMessage.mock.calls.find((call) => call[0].type === "scenario_compile")?.[0];
    act(() => result.current.compileScenario("new"));
    simulateEvent({ type: "scenario_compiled", epoch: 1, requestId: first.requestId, diagnostics: [{ message: "old" }] });
    simulateEvent({ type: "scenario_types", epoch: 1, dts: "old" });
    expect(result.current.scenario.diagnostics).toEqual([]);
    expect(result.current.scenario.types).toBe("old");
    simulateEvent({ type: "scenario_compiled", epoch: 1, requestId: first.requestId + 1, diagnostics: [{ message: "new" }] });
    expect(result.current.scenario.diagnostics).toEqual([{ message: "new" }]);
  });
  it("stops while the scenario module is loading without a worker reply", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.runScenario("source", { seed: "0" }));
    expect(result.current.scenario.status).toBe("loading-module");
    act(() => result.current.stopScenario());
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "scenario_stop" });
    expect(result.current.scenario.status).toBe("stopped");
    simulateEvent({ type: "scenario_started", epoch: 2 });
    expect(result.current.scenario.status).toBe("stopped");
    act(() => vi.advanceTimersByTime(2100));
    expect(mockWorker.terminate).not.toHaveBeenCalled();
  });
  it("drops untagged output and stale warnings", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "test.elf"));
    simulateEvent({
      type: "uart",
      port: 0,
      data: encoded("bad"),
      epoch: undefined as unknown as number,
    });
    simulateEvent({
      type: "rtt",
      data: encoded("bad"),
      format: "raw",
      epoch: undefined as unknown as number,
    });
    simulateEvent({ type: "warning", message: "old", epoch: 0 });
    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(result.current.terminals.rtt.text()).toBe("");
    expect(result.current.warning).toBeNull();
    simulateEvent({ type: "warning", message: "current", epoch: 1 });
    expect(result.current.warning).toBe("current");
  });
  it("clears runtime errors as soon as load or reset begins", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "error", message: "old" });
    act(() => result.current.loadElf(new Uint8Array([1]), "test.elf"));
    expect(result.current.error).toBeNull();
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({ type: "error", message: "another" });
    act(() => result.current.reset());
    expect(result.current.error).toBeNull();
  });
  it("keeps runtime errors after ten seconds until dismissed or loaded", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "error", message: "Worker stopped" });
    act(() => vi.advanceTimersByTime(10_000));
    expect(result.current.error).toBe("Worker stopped");
    act(() => result.current.dismissError());
    expect(result.current.error).toBeNull();
    simulateEvent({ type: "error", message: "Again" });
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.error).toBeNull();
  });

  it("tracks RTT capability from each successful load", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.rttAvailable).toBe(false);
    simulateEvent({ type: "load_done", rtt: true });
    expect(result.current.rttAvailable).toBe(true);
  });
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("resets with the same name, clears outputs, and rejects stale UART epochs", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "good.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({ type: "uart", port: 0, data: encoded("old"), epoch: 1 });
    simulateEvent({ type: "rtt", data: encoded("old RTT"), format: "raw", epoch: 1 });
    simulateEvent({ type: "step_done", tick: 42, ledOn: false, halted: false, haltReason: undefined });
    expect(result.current.tick).toBe(42);
    act(() => result.current.reset());
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "reset" });
    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(result.current.terminals.rtt.text()).toBe("");
    expect(result.current.fileName).toBe("good.elf");
    // Run / Step stay disabled until the reload is confirmed, like a load.
    expect(result.current.loaded).toBe(false);
    expect(result.current.uiState).toBe("loading");
    simulateEvent({ type: "uart", port: 0, data: encoded("stale"), epoch: 1 });
    expect(result.current.terminals.uart[0].text()).toBe("");
    // RTT drained before the reset is just as stale as UART bytes.
    simulateEvent({ type: "rtt", data: encoded("stale RTT"), format: "raw", epoch: 1 });
    expect(result.current.terminals.rtt.text()).toBe("");
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.uiState).toBe("ready");
    expect(result.current.tick).toBe(0);
  });

  it("shows ready after a late state from the run before reset", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "blink.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({
      type: "state",
      tick: 20,
      running: true,
      halted: false,
      haltReason: undefined,
      ledOn: false,
      speed: undefined,
      targetSpeed: "unlimited",
    });
    act(() => result.current.reset());
    simulateEvent({
      type: "state",
      tick: 21,
      running: true,
      halted: false,
      haltReason: undefined,
      ledOn: false,
      speed: undefined,
      targetSpeed: "unlimited",
    });
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({
      type: "state",
      tick: 0,
      running: false,
      halted: false,
      haltReason: undefined,
      ledOn: false,
      speed: undefined,
      targetSpeed: "unlimited",
    });
    expect(result.current.uiState).toBe("ready");
  });

  it("starts with wasmReady=false", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    expect(result.current.wasmReady).toBe(false);
  });

  it("becomes wasmReady after 'ready' + 'init_done' events", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));

    simulateEvent({ type: "ready" });
    // Worker should have been sent an init command
    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "init",
      board: "pico",
    });

    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    expect(result.current.wasmReady).toBe(true);
    expect(result.current.sysClkHz).toBe(125_000_000);
  });

  it("sends load_elf command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    const data = new Uint8Array([1, 2, 3]);
    act(() => result.current.loadElf(data));

    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "load_elf",
      data,
      name: "firmware",
    });
  });

  it("updates loaded on load_done", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    expect(result.current.loaded).toBe(false);
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.loaded).toBe(true);
  });

  it("loads only after acknowledgement and keeps a load error until retry", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    const bytes = new Uint8Array([0xff]);
    act(() => result.current.loadElf(bytes, "bad.elf"));
    expect(result.current.loaded).toBe(false);
    expect(result.current.uiState).toBe("loading");
    simulateEvent({ type: "error", message: "invalid ELF." });
    expect(result.current.loaded).toBe(false);
    expect(result.current.uiState).toBe("load-failed");
    expect(result.current.loadError).toContain("bad.elf");
    expect(result.current.loadError).toBe("Could not load bad.elf: invalid ELF.");
    expect(result.current.loadErrorKind).toBe("load");
    act(() => vi.advanceTimersByTime(6_000));
    expect(result.current.loadError).toContain("bad.elf");
    act(() => result.current.retryLoad());
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "load_elf", data: bytes, name: "bad.elf" });
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.uiState).toBe("ready");
    expect(result.current.loadErrorKind).toBeNull();
    act(() => result.current.loadElf(bytes, "again.elf"));
    expect(result.current.loaded).toBe(false);
    simulateEvent({ type: "error", message: "invalid ELF" });
    expect(result.current.uiState).toBe("load-failed");
  });

  it("marks file read failures explicitly", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.failFileRead("unreadable.elf", "disk error"));
    expect(result.current.loadErrorKind).toBe("read");
    expect(result.current.loadError).toBe("Could not read unreadable.elf: disk error.");
  });

  it.each(["load", "read"])("clears a %s failure after a successful restore", async (failure) => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    if (failure === "load") {
      act(() => result.current.loadElf(new Uint8Array([1]), "bad.elf"));
      simulateEvent({ type: "error", message: "invalid ELF" });
    } else {
      act(() => result.current.failFileRead("bad.elf", "disk error"));
    }
    expect(result.current.uiState).toBe("load-failed");
    let restore!: Promise<unknown>;
    act(() => { restore = result.current.restoreState(new Uint8Array([9])); });
    simulateEvent({ type: "state_restored", epoch: failure === "load" ? 2 : 1, tick: 42, firmware: null, rtt: null });
    await restore;
    expect(result.current.uiState).toBe("paused");
    expect(result.current.loadError).toBeNull();
    expect(result.current.loadErrorKind).toBeNull();
    expect(result.current.sampleError).toBeNull();
  });
  it("restores the sample loader source after a failed ELF load", async () => {
    const { result } = renderHook(() => {
      const emu = useEmulatorWorker("pico");
      return { emu, loader: useSampleLoader("pico", emu) };
    });
    act(() => result.current.loader.loadFile(new Uint8Array([1]), "bad.elf"));
    simulateEvent({ type: "error", message: "invalid ELF" });
    expect(result.current.loader.source).toBeNull();
    let restore!: Promise<unknown>;
    act(() => { restore = result.current.emu.restoreState(new Uint8Array([9])); });
    simulateEvent({ type: "state_restored", epoch: 2, tick: 42, firmware: null, rtt: null });
    await restore;
    expect(result.current.loader.source).toEqual({ kind: "file", name: "bad.elf", bytes: new Uint8Array([1]) });
  });

  it("hands a file read to snapshot restore without requiring firmware", async () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: emptyInputs });
    act(() => { expect(result.current.beginFileRead()).toBe(true); });
    let restore!: Promise<unknown>;
    act(() => {
      result.current.finishFileRead();
      restore = result.current.restoreState(new Uint8Array([9]));
    });
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith(expect.objectContaining({ type: "restore_state" }));
    simulateEvent({ type: "state_restored", epoch: 1, tick: 42, firmware: null, rtt: null });
    await restore;
    expect(result.current.loaded).toBe(true);
    expect(result.current.tick).toBe(42);
    expect(result.current.resetAvailable).toBe(false);
  });

  it("pauses a running emulator before it loads other firmware", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({ type: "state", tick: 1, halted: false, haltReason: undefined, running: true, ledOn: false, speed: 1, targetSpeed: 1 });
    expect(result.current.running).toBe(true);
    mockWorker.postMessage.mockClear();
    act(() => { expect(result.current.beginSampleLoad("next.elf")).toBe(true); });
    act(() => result.current.loadElf(new Uint8Array([2]), "next.elf"));
    expect(mockWorker.postMessage.mock.calls.map(([message]) => message.type)).toEqual(["pause", "load_elf"]);
    expect(result.current.running).toBe(false);
  });

  it("rejects state requests during a file read and gives a pending restore its own error", async () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.beginFileRead());
    await expect(result.current.saveState(true)).rejects.toThrow(/Pause a loaded emulator/);
    await expect(result.current.restoreState(new Uint8Array([1]))).rejects.toThrow(/emulator is busy/);
    act(() => result.current.failFileRead("next.elf", "read failed"));
    act(() => result.current.dismissError());
    let first!: Promise<unknown>;
    act(() => { first = result.current.restoreState(new Uint8Array([1])); });
    await expect(result.current.restoreState(new Uint8Array([2]))).rejects.toThrow("A snapshot restore is already in progress.");
    simulateEvent({ type: "state_error", message: "bad state" });
    await expect(first).rejects.toThrow("bad state");
    expect(result.current.error).toBeNull();
    simulateEvent({ type: "state_error", message: "unclaimed" });
    expect(result.current.error).toBe("unclaimed");
  });

  it("allows recording export after a fresh load following restore", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "recording", epoch: 1, state: "invalid", reason: "restored from a snapshot" });
    expect(exportBlockReason(result.current.recording)).toMatch(/restored/);
    simulateEvent({ type: "recording", epoch: 2, state: "fresh" });
    expect(exportBlockReason(result.current.recording)).toBeUndefined();
  });

  it("keeps loaded firmware usable when another file cannot be read", () => {
    // The read fails in the page before any load_elf reaches the worker,
    // so the worker still holds current.elf.
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "current.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => expect(result.current.beginFileRead()).toBe(true));
    expect(result.current.loadInProgress).toBe(true);
    const commandCount = mockWorker.postMessage.mock.calls.length;
    act(() => result.current.reset());
    expect(mockWorker.postMessage).toHaveBeenCalledTimes(commandCount);
    act(() => result.current.failFileRead("unreadable.elf", "disk error"));
    expect(result.current.loadInProgress).toBe(false);
    expect(result.current.loaded).toBe(true);
    expect(result.current.uiState).toBe("ready");
    expect(result.current.fileName).toBe("current.elf");
    expect(result.current.loadError).toBeNull();
    expect(result.current.error).toBe(
      "Could not read unreadable.elf: disk error. current.elf is still " +
        "loaded; choose the file again to retry.",
    );
    // Reset still re-sends the firmware the worker holds.
    act(() => result.current.reset());
    expect(mockWorker.postMessage).toHaveBeenLastCalledWith({ type: "reset" });
  });

  it("restores paused firmware after a sample fetch fails before loading", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.loadElf(new Uint8Array([1]), "current.elf"));
    simulateEvent({ type: "load_done", rtt: false });
    simulateEvent({ type: "step_done", tick: 42, ledOn: false, halted: false, haltReason: undefined });
    const commandCount = mockWorker.postMessage.mock.calls.length;

    act(() => result.current.beginSampleLoad("blink.elf"));
    act(() => result.current.failSampleLoad("blink.elf", "Blink", "network error"));

    expect(mockWorker.postMessage).toHaveBeenCalledTimes(commandCount);
    expect(result.current.loaded).toBe(true);
    expect(result.current.fileName).toBe("current.elf");
    expect(result.current.uiState).toBe("paused");
    expect(result.current.sampleError).toBe("Could not load sample Blink: network error. current.elf is still loaded.");
    expect(result.current.loadError).toBeNull();
    act(() => vi.advanceTimersByTime(10_000));
    expect(result.current.sampleError).not.toBeNull();
  });

  it("shows load-failed when a sample fetch fails without firmware", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    act(() => result.current.beginSampleLoad("blink.elf"));
    act(() => result.current.failSampleLoad("blink.elf", "Blink", "checksum mismatch"));
    expect(result.current.loaded).toBe(false);
    expect(result.current.fileName).toBe("blink.elf");
    expect(result.current.uiState).toBe("load-failed");
    expect(result.current.loadError).toBe("Could not load blink.elf: checksum mismatch.");
    expect(result.current.sampleError).toBeNull();
  });

  it("sends run command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.run());
    expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "run" });
  });

  it("sends pause command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.pause());
    expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "pause" });
  });

  it("sends step command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.step());
    expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "step" });
  });

  it("updates state on state event", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({
      type: "state",
      tick: 42000,
      ledOn: true,
      halted: false,
      haltReason: undefined,
      running: true,
      speed: 0.5,
      targetSpeed: "unlimited",
    });

    expect(result.current.tick).toBe(42000);
    expect(result.current.ledOn).toBe(true);
    expect(result.current.running).toBe(true);
    expect(result.current.speed).toBe(0.5);
  });

  it("accumulates UART output", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 0, data: encoded("hello"), epoch: 0 });
    expect(result.current.terminals.uart[0].text()).toBe("hello");

    simulateEvent({ type: "uart", port: 0, data: encoded(" world"), epoch: 0 });
    expect(result.current.terminals.uart[0].text()).toBe("hello world");
  });

  // ---- WF-D: per-port UART output ----

  it("exposes exactly MAX_UART_PORTS output slots", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    expect(result.current.terminals.uart).toHaveLength(MAX_UART_PORTS);
  });

  it("isolates Blue Pill USART3 and clears it on reload", () => {
    const { result } = renderHook(() => useEmulatorWorker("blue-pill"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 8_000_000, inputs: emptyInputs });
    simulateEvent({ type: "uart", port: 2, data: encoded("three"), epoch: 0 });
    expect(result.current.terminals.uart.slice(0, 3).map(port => port.text())).toEqual(["", "", "three"]);
    act(() => result.current.loadElf(new Uint8Array([1])));
    expect(result.current.terminals.uart.slice(0, 3).map(port => port.text())).toEqual(["", "", ""]);
  });

  it("accumulates UART1 output in its own slot", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 1, data: encoded("one"), epoch: 0 });
    simulateEvent({ type: "uart", port: 1, data: encoded("-two"), epoch: 0 });

    expect(result.current.terminals.uart[1].text()).toBe("one-two");
  });

  it("keeps ports isolated — UART1 traffic never lands in UART0", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 0, data: encoded("zero"), epoch: 0 });
    simulateEvent({ type: "uart", port: 1, data: encoded("one"), epoch: 0 });

    expect(result.current.terminals.uart[0].text()).toBe("zero");
    expect(result.current.terminals.uart[1].text()).toBe("one");
  });

  it("leaves the other port referentially identical", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 0, data: encoded("stable"), epoch: 0 });
    const port0Before = result.current.terminals.uart[0];

    simulateEvent({ type: "uart", port: 1, data: encoded("churn"), epoch: 0 });

    expect(result.current.terminals.uart[0]).toBe(port0Before);
  });

  it("warns instead of silently dropping output for an unhandled port", () => {
    // Unreachable while the worker only drains BOARD_UART_PORTS, but
    // "the component's output vanished" is the hardest symptom to diagnose
    // from a bug report, so the one path that could cause it says so.
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const { result } = renderHook(() => useEmulatorWorker("pico"));
      simulateEvent({ type: "ready" });
      simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

      simulateEvent({ type: "uart", port: 7, data: encoded("nowhere"), epoch: 0 });

      expect(warn).toHaveBeenCalledWith(expect.stringContaining("port 7"));
      // And it must not have been misrouted into a real port's pane.
      expect(result.current.terminals.uart[0].text()).toBe("");
      expect(result.current.terminals.uart[1].text()).toBe("");
    } finally {
      warn.mockRestore();
    }
  });

  it("keeps the last PHY speed until a change or a new worker", () => {
    const { result } = renderHook(() => useEmulatorWorker("nucleo-h743zi2"));
    const step = { type: "step_done", tick: 1, ledOn: false, halted: false, haltReason: undefined } as const;
    simulateEvent({ ...step, linkMbps: 100 });
    simulateEvent(step);
    expect(result.current.linkMbps).toBe(100);
    simulateEvent({ type: "ready" });
    expect(result.current.linkMbps).toBe(0);
  });

  it("updates state on step_done", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({
      type: "step_done",
      tick: 1,
      ledOn: false,
      halted: false,
      haltReason: undefined,
    });

    expect(result.current.tick).toBe(1);
    expect(result.current.ledOn).toBe(false);
  });

  it("sets error on error event", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "error", message: "something broke" });
    expect(result.current.error).toBe("something broke");
  });

  it("replays the selected speed on worker replacement and board remount", () => {
    const session = renderHook(() => useBootSettings());
    const first = renderHook((board: Board) => useEmulatorWorker(board, session.result.current),
      { initialProps: "pico" as Board });
    act(() => first.result.current.setTargetSpeed(0.5));
    const check = () => {
      simulateEvent({ type: "ready" });
      simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: emptyInputs });
      expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "set_speed", target: 0.5 });
    };
    first.rerender("pico2");
    check();
    first.unmount();
    const next = renderHook(() => useEmulatorWorker("pico", session.result.current));
    check();
    expect(next.result.current.targetSpeed).toBe(0.5);
  });

  it("sends set_speed command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.setTargetSpeed(1.0));
    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "set_speed",
      target: 1.0,
    });
  });

  it("resets state on loadElf (new firmware load)", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    // Simulate some state
    simulateEvent({ type: "uart", port: 0, data: encoded("old output"), epoch: 0 });
    simulateEvent({ type: "uart", port: 1, data: encoded("old uart1 output"), epoch: 0 });
    simulateEvent({
      type: "state",
      tick: 1000,
      ledOn: true,
      halted: false,
      haltReason: undefined,
      running: true,
      speed: 0.5,
      targetSpeed: "unlimited",
    });

    // Load new ELF
    act(() => result.current.loadElf(new Uint8Array([1])));

    // WF-D: every port's terminal clears, not just UART0 — a stale
    // UART1 tail surviving the load would look like the new firmware
    // printing something it never printed.
    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(result.current.terminals.uart[1].text()).toBe("");
  });

  // ---- WF-G: stale UART events across a firmware reload ----

  it("drops uart events left in flight from before loadElf", () => {
    // `loadElf` clears the terminals synchronously, but an event the
    // worker posted just before the reload is still queued on the main
    // thread and arrives afterwards. Without the generation tag it lands
    // in a terminal the user just watched empty, reading as the new
    // firmware's first output.
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 0, data: encoded("old output"), epoch: 0 });

    act(() => result.current.loadElf(new Uint8Array([1])));

    // In flight when the reset happened — tagged with the closed
    // generation, so it must not reappear.
    simulateEvent({ type: "uart", port: 0, data: encoded("stale tail"), epoch: 0 });
    simulateEvent({ type: "uart", port: 1, data: encoded("stale uart1"), epoch: 0 });

    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(result.current.terminals.uart[1].text()).toBe("");

    // Post-reload output carries the new generation and is kept.
    simulateEvent({ type: "uart", port: 0, data: encoded("fresh"), epoch: 1 });
    expect(result.current.terminals.uart[0].text()).toBe("fresh");
  });

  it("keeps accepting output after two consecutive loads", () => {
    // Guards an off-by-one in the generation comparison: the second
    // load's events must not be judged against the first load's number.
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    act(() => result.current.loadElf(new Uint8Array([2])));

    simulateEvent({ type: "uart", port: 0, data: encoded("first load"), epoch: 1 });
    expect(result.current.terminals.uart[0].text()).toBe("");

    simulateEvent({ type: "uart", port: 0, data: encoded("second load"), epoch: 2 });
    expect(result.current.terminals.uart[0].text()).toBe("second load");
  });

  it("resets the expected generation when the worker is replaced", () => {
    // Switching boards tears the worker down and starts a fresh one,
    // which counts from 0 again. A carried-over expectation would
    // discard every byte the new board ever printed.
    const { result, rerender } = renderHook(
      ({ board }: { board: Board }) => useEmulatorWorker(board),
      { initialProps: { board: "pico" as Board } },
    );
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    act(() => result.current.loadElf(new Uint8Array([1])));

    rerender({ board: "arduino-uno" as Board });
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 16_000_000, inputs: emptyInputs });

    simulateEvent({ type: "uart", port: 0, data: encoded("new board"), epoch: 0 });
    expect(result.current.terminals.uart[0].text()).toBe("new board");
  });

  it("ignores late initialization and output across rapid board changes", () => {
    const { result, rerender } = renderHook((board: Board) => useEmulatorWorker(board),
      { initialProps: "pico" as Board });
    const first = mockWorker;
    rerender("pico2");
    const second = mockWorker;
    rerender("pico");
    for (const retired of [second, first]) {
      expect(retired.terminate).toHaveBeenCalledOnce();
      act(() => {
        for (const data of [
          { type: "init_done", sysClkHz: 1, inputs: emptyInputs },
          { type: "uart", epoch: 0, port: 0, data: encoded("stale") },
        ] satisfies WorkerEvent[]) {
          retired.onmessage?.(new MessageEvent("message", { data }));
        }
      });
    }
    expect(result.current.wasmReady).toBe(false);
    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(mockWorker.postMessage).not.toHaveBeenCalled();
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125000000, inputs: emptyInputs });
    expect(result.current.wasmReady).toBe(true);
    expect(result.current.sysClkHz).toBe(125000000);
  });

  it("ignores events from the replaced worker after a board switch", () => {
    // WF-H: `terminate()` does not recall messages the old worker had
    // already dispatched. Once the board switch resets the expected UART
    // generation to 0, an old epoch-0 `uart` event would pass the epoch
    // check and land in the new board's terminal; `rtt` has no epoch at
    // all. The handler must recognise it belongs to a retired worker.
    const { result, rerender } = renderHook(
      ({ board }: { board: Board }) => useEmulatorWorker(board),
      { initialProps: { board: "pico" as Board } },
    );
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    const oldWorker = mockWorker;

    rerender({ board: "arduino-uno" as Board });
    expect(mockWorker).not.toBe(oldWorker);
    expect(oldWorker.terminate).toHaveBeenCalled();
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 16_000_000, inputs: emptyInputs });
    mockWorker.postMessage.mockClear();

    // Late deliveries from the retired worker.
    const late = (event: WorkerEvent) =>
      act(() => {
        oldWorker.onmessage?.(new MessageEvent("message", { data: event }));
      });
    late({ type: "uart", port: 0, data: encoded("old pico tail"), epoch: 0 });
    late({ type: "uart", port: 1, data: encoded("old pico uart1"), epoch: 0 });
    late({ type: "rtt", data: "old rtt", format: "defmt", epoch: 0 });
    late({ type: "error", message: "old worker error" });
    late({ type: "ready" });

    expect(result.current.terminals.uart[0].text()).toBe("");
    expect(result.current.terminals.uart[1].text()).toBe("");
    expect(result.current.terminals.rtt.text()).toBe("");
    expect(result.current.terminals.defmt.snapshot().hasOutput).toBe(false);
    expect(result.current.error).toBeNull();
    expect(result.current.sysClkHz).toBe(16_000_000);
    // A stale `ready` must not re-init the new worker with the old board.
    expect(mockWorker.postMessage).not.toHaveBeenCalled();

    // The live worker is unaffected by the guard.
    simulateEvent({ type: "uart", port: 0, data: encoded("uno"), epoch: 0 });
    simulateEvent({ type: "rtt", data: encoded("uno rtt"), format: "raw", epoch: 0 });
    expect(result.current.terminals.uart[0].text()).toBe("uno");
    expect(result.current.terminals.rtt.text()).toBe("uno rtt");
  });

  it("terminates worker on unmount", () => {
    const { unmount } = renderHook(() => useEmulatorWorker("pico"));
    unmount();
    expect(mockWorker.terminate).toHaveBeenCalled();
  });

  // ---- UI-5: debug snapshot subscription ----

  it("subscribeDebugSnapshot forwards intervalMs to the worker", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.subscribeDebugSnapshot(500));

    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "subscribe_debug_snapshot",
      intervalMs: 500,
    });
  });

  it("subscribeDebugSnapshot with no arg omits intervalMs", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.subscribeDebugSnapshot());

    // Undefined → worker falls back to its default. Ensure the shape is
    // still emitted verbatim so the worker can distinguish "no arg" from
    // "arg=undefined".
    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "subscribe_debug_snapshot",
      intervalMs: undefined,
    });
  });

  it("unsubscribeDebugSnapshot sends the corresponding command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.unsubscribeDebugSnapshot());

    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "unsubscribe_debug_snapshot",
    });
  });

  it("requestDebugSnapshot sends the one-shot command", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    act(() => result.current.requestDebugSnapshot());

    expect(mockWorker.postMessage).toHaveBeenCalledWith({
      type: "request_debug_snapshot",
    });
  });

  it("forgets the memory layout as soon as the firmware or the board changes", () => {
    const { result, rerender } = renderHook(({ board }) => useEmulatorWorker(board), { initialProps: { board: "pico" as Board } });
    const start = () => {
      simulateEvent({ type: "ready" });
      simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    };
    start();
    act(() => result.current.loadElf(new Uint8Array([1])));
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.memoryParts).toEqual([]);
    act(() => result.current.loadElf(new Uint8Array([2])));
    expect(result.current.memoryParts).toBeNull();
    simulateEvent({ type: "load_done", rtt: false });
    expect(result.current.memoryParts).toEqual([]);
    rerender({ board: "pico2" });
    simulateEvent({ type: "ready" });
    expect(result.current.memoryParts).toBeNull();
  });

  it("resets debugSnapshotRaw to null on loadElf (stale envelope guard)", () => {
    // UI-5 follow-up: the previous firmware's snapshot is stale the
    // moment we load a new one — the hook must drop it before the worker
    // even acknowledges the load so the DebugDrawer never paints stale
    // register / DMA state during the load window.
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    const payload = JSON.stringify({
      schema_version: 1,
      board: "pico",
      tick: 7,
    });
    simulateEvent({ type: "debug_snapshot", tick: 7, data: payload });
    expect(result.current.debugSnapshotRaw).toBe(payload);

    act(() => result.current.loadElf(new Uint8Array([1])));
    expect(result.current.debugSnapshotRaw).toBeNull();
  });

  // ---- UI-6: GPIO snapshot state on state / step_done ----
  it("updates gpio state from state event", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    expect(result.current.gpio).toBeUndefined();

    simulateEvent({
      type: "state",
      tick: 100,
      ledOn: false,
      halted: false,
      haltReason: undefined,
      running: true,
      speed: undefined,
      targetSpeed: "unlimited",
      gpio: { pinCount: 30, outputLo: 0x2000000, outputEnableLo: 0x2000000 },
    });

    expect(result.current.gpio).toEqual({
      pinCount: 30,
      outputLo: 0x2000000,
      outputEnableLo: 0x2000000,
    });
  });

  it("updates gpio state from step_done event", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico2"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 150_000_000, inputs: emptyInputs });

    simulateEvent({
      type: "step_done",
      tick: 1,
      ledOn: false,
      halted: false,
      haltReason: undefined,
      gpio: {
        pinCount: 48,
        outputLo: 0x2000000,
        outputHi: 1,
        outputEnableLo: 0x2000000,
        outputEnableHi: 1,
      },
    });

    expect(result.current.gpio).toEqual({
      pinCount: 48,
      outputLo: 0x2000000,
      outputHi: 1,
      outputEnableLo: 0x2000000,
      outputEnableHi: 1,
    });
  });

  it("resets gpio to undefined on loadElf (stale snapshot guard)", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({
      type: "step_done",
      tick: 1,
      ledOn: false,
      halted: false,
      haltReason: undefined,
      gpio: { pinCount: 30, outputLo: 1, outputEnableLo: 1 },
    });
    expect(result.current.gpio).toBeDefined();

    act(() => result.current.loadElf(new Uint8Array([1])));
    expect(result.current.gpio).toBeUndefined();
  });

  it("does not clobber gpio when event omits the field", () => {
    // Backcompat: older test paths / stale events may lack gpio;
    // the hook must not overwrite the last known snapshot with undefined.
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({
      type: "state",
      tick: 100,
      ledOn: false,
      halted: false,
      haltReason: undefined,
      running: true,
      speed: undefined,
      targetSpeed: "unlimited",
      gpio: { pinCount: 30, outputLo: 5, outputEnableLo: 5 },
    });
    simulateEvent({
      type: "state",
      tick: 200,
      ledOn: false,
      halted: false,
      haltReason: undefined,
      running: true,
      speed: undefined,
      targetSpeed: "unlimited",
      // no gpio field
    });
    expect(result.current.gpio).toEqual({
      pinCount: 30,
      outputLo: 5,
      outputEnableLo: 5,
    });
  });

  // ---- UI-7: pushUartRx ----

  it("pushUartRx encodes strings as UTF-8 bytes", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    mockWorker.postMessage.mockClear();

    act(() => result.current.pushUartRx(0, "hi\n"));

    expect(mockWorker.postMessage).toHaveBeenCalledTimes(1);
    const cmd = mockWorker.postMessage.mock.calls[0][0];
    expect(cmd.type).toBe("push_uart_rx");
    expect(cmd.port).toBe(0);
    expect(Array.from(cmd.data as Uint8Array)).toEqual([0x68, 0x69, 0x0a]);
  });

  it("pushUartRx accepts a Uint8Array directly and forwards to the worker", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    mockWorker.postMessage.mockClear();

    const raw = new Uint8Array([0x00, 0xff, 0x42]);
    act(() => result.current.pushUartRx(1, raw));

    const cmd = mockWorker.postMessage.mock.calls[0][0];
    expect(cmd.port).toBe(1);
    expect(cmd.data).toBe(raw);
  });

  it("pushUartRx with empty string is a no-op", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });
    mockWorker.postMessage.mockClear();

    act(() => result.current.pushUartRx(0, ""));
    act(() => result.current.pushUartRx(0, new Uint8Array()));

    expect(mockWorker.postMessage).not.toHaveBeenCalled();
  });

  it("pushUartRx after unmount is silently dropped (stale worker guard)", () => {
    const { result, unmount } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    const pushUartRx = result.current.pushUartRx;
    unmount();
    // Snapshot the postMessage mock from the (now-terminated) worker.
    const postCallsBefore = mockWorker.postMessage.mock.calls.length;
    expect(() => pushUartRx(0, "x")).not.toThrow();
    // No new command reached the stale worker instance.
    expect(mockWorker.postMessage.mock.calls.length).toBe(postCallsBefore);
  });

  // ---- UI-7 follow-up: warning auto-clear + dismiss ----

  it("warning auto-clears after 5 seconds", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "warning", epoch: 0, message: "queue overflow" });
    expect(result.current.warning).toBe("queue overflow");

    act(() => {
      vi.advanceTimersByTime(4999);
    });
    expect(result.current.warning).toBe("queue overflow");

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current.warning).toBeNull();
  });

  it("a new warning resets the auto-clear timer", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "warning", epoch: 0, message: "first" });
    act(() => {
      vi.advanceTimersByTime(4000);
    });
    // Still showing first, but only 1 s left on its timer.
    expect(result.current.warning).toBe("first");

    simulateEvent({ type: "warning", epoch: 0, message: "second" });
    // The new warning should not evaporate at t=5000 (which was the
    // original first-warning deadline) — the timer must have reset.
    act(() => {
      vi.advanceTimersByTime(4999);
    });
    expect(result.current.warning).toBe("second");

    act(() => {
      vi.advanceTimersByTime(1);
    });
    expect(result.current.warning).toBeNull();
  });

  it("dismissWarning clears the warning immediately", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "warning", epoch: 0, message: "port out of range" });
    expect(result.current.warning).toBe("port out of range");

    act(() => result.current.dismissWarning());
    expect(result.current.warning).toBeNull();
  });

  it("unmount cancels the pending warning-clear timer", () => {
    // Regression: without the cleanup, the setTimeout callback would
    // still fire on a torn-down hook and call setState on an unmounted
    // component (React 18 will warn / 19 will silently drop it).
    const { result, unmount } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    simulateEvent({ type: "warning", epoch: 0, message: "x" });
    expect(result.current.warning).toBe("x");

    unmount();
    // Advancing past the deadline must not throw / warn — the timer
    // was cleared on unmount.
    expect(() => {
      act(() => {
        vi.advanceTimersByTime(10_000);
      });
    }).not.toThrow();
  });

  it("stores the raw envelope from debug_snapshot events", () => {
    const { result } = renderHook(() => useEmulatorWorker("pico"));
    simulateEvent({ type: "ready" });
    simulateEvent({ type: "init_done", sysClkHz: 125_000_000, inputs: emptyInputs });

    expect(result.current.debugSnapshotRaw).toBeNull();

    const payload = JSON.stringify({
      schema_version: 1,
      board: "pico",
      tick: 42,
    });
    simulateEvent({ type: "debug_snapshot", tick: 42, data: payload });

    expect(result.current.debugSnapshotRaw).toBe(payload);
  });
});

it("replays components, accepts live status and surfaces rejected edits", () => {
  const components = ["24c02@0x50,scl=PB6,sda=PB7"];
  const { result } = renderHook(() => useEmulatorWorker("blue-pill", { speed: 1, setSpeed: vi.fn(), mmio: "strict", rom: null, apply: vi.fn(), components }));
  simulateEvent({ type: "init_done", sysClkHz: 1, inputs: emptyInputs });
  expect(mockWorker.postMessage).toHaveBeenCalledWith({ type: "set_components", specs: components });
  const live = { mode: "direct", mmio: "strict" } as const;
  simulateEvent({ type: "boot_config", config: { mmio: "strict", bootRom: null, components: [] }, live });
  expect(result.current.bootConfigReady).toBe(false);
  simulateEvent({ type: "boot_config", config: { mmio: "strict", bootRom: null, components }, live });
  expect(result.current.bootConfigReady).toBe(true);
  simulateEvent({ type: "bus_components", epoch: 0, supported: true, componentStatus: [] });
  expect(result.current.busComponents.supported).toBe(true);
  act(() => result.current.setComponents(["bad"]));
  simulateEvent({ type: "error", message: "line 1: unknown model" });
  expect(result.current.busComponents.error).toBe("line 1: unknown model");
  expect(result.current.bootSettingBusy).toBe(false);
});

it("clears capture on load and ignores old frames", () => {
  const { result } = renderHook(() => useEmulatorWorker("nucleo-h743zi2"));
  const event = { type: "ethernet_frames", epoch: 0, bytes: new Uint8Array(11) } as const;
  simulateEvent(event);
  expect(result.current.capture.count).toBe(1);
  act(() => result.current.loadElf(Uint8Array.of(1)));
  simulateEvent(event);
  expect(result.current.capture.count).toBe(0);
  const action = { kind: "ethernet", plugged: true } as const;
  act(() => result.current.sendBoardInput(action));
  expect(result.current.pendingEthernet).toBe(true);
  simulateEvent({ type: "input_applied", epoch: 1, entry: { tick: 0, action } });
  expect(result.current.pendingEthernet).toBe(false);
  expect(result.current.recording.ethernet).toBe(true);
  simulateEvent({ type: "load_done", rtt: null });
  simulateEvent({ ...event, epoch: 1 });
  expect(result.current.capture.count).toBe(1);
  act(() => result.current.runScenario("", { seed: "0" }));
  simulateEvent({ type: "scenario_started", epoch: 2 });
  expect(result.current.capture.count).toBe(0);
  simulateEvent({ ...event, epoch: 2 });
  simulateEvent({ type: "host_drives", epoch: 2, driven: {}, analog: {}, ethernet: false });
  simulateEvent({ type: "scenario_stopped", epoch: 2, tick: 7 });
  expect(result.current.recording.ethernet).toBe(false);
  expect(result.current.capture.count).toBe(1);
  simulateEvent({ type: "host_drives", epoch: 3, driven: {}, analog: {}, ethernet: true });
  simulateEvent({ type: "state_restored", epoch: 3, tick: 100, firmware: null, rtt: null });
  expect(result.current.recording.ethernet).toBe(true);
  expect(result.current.capture.count).toBe(0);
});

it.each([false, true])("keeps Ethernet on NRST and clears it on board switch (pending %s)", pending => {
  const { result, rerender } = renderHook((board: Board) => useEmulatorWorker(board),
    { initialProps: "nucleo-h743zi2" as Board });
  simulateEvent({ type: "input_applied", epoch: 0, entry: { tick: 0, action: { kind: "ethernet", plugged: true } } });
  simulateEvent({ type: "ethernet_frames", epoch: 0, bytes: new Uint8Array(11) });
  simulateEvent({ type: "input_applied", epoch: 0, entry: { tick: 1, action: { kind: "reset" } } });
  expect(result.current.recording.ethernet).toBe(true);
  expect(result.current.capture.count).toBe(1);
  if (pending) act(() => result.current.sendBoardInput({ kind: "ethernet", plugged: false }));
  expect(result.current.pendingEthernet).toBe(pending);
  rerender("nucleo-h753zi");
  simulateEvent({ type: "ready" });
  expect(result.current.capture.count).toBe(0);
  expect(result.current.recording.ethernet).toBe(false);
  expect(result.current.pendingEthernet).toBe(false);
  act(() => result.current.sendBoardInput({ kind: "ethernet", plugged: true }));
  expect(result.current.pendingEthernet).toBe(true);
});

function encoded(text: string) { return new TextEncoder().encode(text); }

it("returns stale frame buffers without painting them",()=>{
 const {result}=renderHook(()=>useEmulatorWorker("pico"));
 act(()=>result.current.loadElf(new Uint8Array([1])));
 const getContext=vi.fn();
 result.current.canvas.current=Object.assign(document.createElement("canvas"),{getContext});
 const buffer=new ArrayBuffer(4);
 simulateEvent({type:"frame",width:1,height:1,flags:3,epoch:0,buffer});
 expect(getContext).not.toHaveBeenCalled();
 expect(mockWorker.postMessage).toHaveBeenCalledWith({type:"frame_return",buffer},[buffer]);
});

it("waits for the wiring acknowledgment and rolls back a rejected project",async()=>{
 const {result}=renderHook(()=>useEmulatorWorker("pico"));
 act(()=>result.current.loadElf(new Uint8Array([1]),"old.elf"));
 simulateEvent({type:"load_done",rtt:false});
 act(()=>{result.current.beginSampleLoad("new.elf");});
 const data=new Uint8Array([2]);
 const specs=["button,pin=GP6,name=A"];
 const pending=result.current.loadProject(data,"new.elf",specs);
 expect(mockWorker.postMessage).toHaveBeenLastCalledWith({type:"prepare_project",specs});
 simulateEvent({type:"project_prepared"});
 expect(mockWorker.postMessage).toHaveBeenLastCalledWith({type:"load_project",name:"new.elf",data});
 simulateEvent({type:"project_failed",message:"bad image"});
 await expect(pending).rejects.toThrow("bad image");
 act(()=>result.current.failSampleLoad("new.elf","new","bad image"));
 expect(result.current.loaded).toBe(true);
 expect(result.current.fileName).toBe("old.elf");
});
