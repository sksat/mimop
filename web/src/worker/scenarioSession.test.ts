import { describe, expect, it, vi } from "vitest";
import { createScenarioSession, type ScenarioSessionContext } from "./scenarioSession";
import type { ScenarioBridgeLike } from "./emulator.worker";
import type { WorkerEvent } from "./protocol";

function fixture(start: object, resumes: object[] = [], compiled: object = { ok: true }) {
  const events: WorkerEvent[] = [];
  const scheduled: Array<() => void> = [];
  const bridge = {
    load_elf: vi.fn(), free: vi.fn(), current_tick: vi.fn(() => 0),
    drain_rtt_bytes: vi.fn(() => new Uint8Array()),
    ethernet_cable: vi.fn(() => true),
    host_gpio_drives_json: vi.fn(() => '{"2":"high"}'),
    host_adc_inputs_json: vi.fn(() => '{"0":1650}'),
    scenario_start: vi.fn(() => JSON.stringify(start)),
    scenario_resume: vi.fn(() => JSON.stringify(resumes.shift())),
    scenario_stop: vi.fn(() => JSON.stringify({ tick: 4 })),
  } as unknown as ScenarioBridgeLike;
  let emu: ScenarioBridgeLike | null = { ...bridge, free: vi.fn() };
  let epoch = 0;
  let timerId: ReturnType<typeof setTimeout> | null = null;
  let lastStateWallTime = 0;
  const ctx: ScenarioSessionContext = {
    post: (event) => events.push(event),
    loadScenarioModule: async () => ({ create: () => bridge, compile: () => JSON.stringify(compiled), types: () => "types" }),
    now: () => 100,
    get emu() { return emu; }, set emu(value) { emu = value as ScenarioBridgeLike | null; },
    get board() { return "pico"; },
    get generation() { return epoch; }, set generation(value) { epoch = value; },
    get lastGoodElf() { return new Uint8Array([1]); },
    get bootRomBytes() { return null; }, postBootConfig: vi.fn(), postBusComponents: vi.fn(), resetWarningCursor: vi.fn(), pollMmioWarnings: vi.fn(),
    get running() { return false; },
    get timerId() { return timerId; }, set timerId(value) { timerId = value; },
    get targetSpeed() { return "unlimited" as const; },
    get cachedSysClkHz() { return 125_000_000; },
    get lastStateWallTime() { return lastStateWallTime; }, set lastStateWallTime(value) { lastStateWallTime = value; },
    get zeroDelayScheduler() { return { schedule: (callback: () => void) => scheduled.push(callback), cancel: () => { scheduled.length = 0; } }; },
    get debugSnapshotSubscribed() { return false; },
    stopScheduling: () => { scheduled.length = 0; }, drainUart: vi.fn(), drainRtt: vi.fn(),
    readState: () => ({ tick: 0, ledOn: undefined, ledRgb: undefined, halted: false, haltReason: undefined, gpio: undefined }),
    emitDebugSnapshotNow: vi.fn(), maybeEmitDebugSnapshot: vi.fn(), postPausedState: vi.fn(), clearPendingUartRx: vi.fn(), discardAllUartTx: vi.fn(),
  };
  return { session: createScenarioSession(ctx), ctx, bridge, events, scheduled };
}

const run = { type: "scenario_run" as const, source: "", seed: "0" };
describe("scenario session", () => {
  it("starts, resumes in slices, then reports completion", async () => {
    const f = fixture({ status: "running", tick: 0 }, [{ status: "running", tick: 1 }, { status: "done", tick: 2, passed: true, text: "pass" }]);
    f.session.handle(run);
    await vi.waitFor(() => expect(f.events.some((event) => event.type === "scenario_started")).toBe(true));
    expect(f.scheduled).toHaveLength(1);
    f.scheduled.shift()?.();
    expect(f.scheduled).toHaveLength(1);
    f.scheduled.shift()?.();
    expect(f.events).toContainEqual(expect.objectContaining({ type: "scenario_done", tick: 2, passed: true }));
    expect(f.events).toContainEqual({ type: "host_drives", ethernet: true, epoch: 1, driven: { 2: "high" }, analog: { 0: 1650 } });
  });
  it("replays wiring before loading and blocks edits during execution", async () => {
    const f = fixture({ status: "running", tick: 0 });
    const components = ["24c02@0x50,scl=PB8,sda=PB9", "spi-echo,sck=PA5,mosi=PA7"];
    f.ctx.emu!.config_json = () => JSON.stringify({ mmio: "strict", bootRom: null, components });
    f.bridge.set_components = vi.fn();
    f.session.handle(run);
    await vi.waitFor(() => expect(f.scheduled).toHaveLength(1));
    expect(f.bridge.set_components).toHaveBeenCalledWith(components.join("\n"));
    expect(f.bridge.set_components).toHaveBeenCalledBefore(vi.mocked(f.bridge.load_elf));
    expect(f.session.gate({ type: "set_components", specs: [] })).toBe(true);
    expect(f.events.at(-1)).toMatchObject({ type: "error", message: expect.stringMatching(/Stop the scenario/) });
  });
  it("stops and gates ordinary commands while running", async () => {
    const f = fixture({ status: "running", tick: 0 });
    f.session.handle(run);
    await vi.waitFor(() => expect(f.scheduled).toHaveLength(1));
    expect(f.session.gate({ type: "board_input", action: { kind: "ethernet", plugged: false } })).toBe(true);
    expect(f.session.gate({ type: "step" })).toBe(true);
    expect(f.events).toContainEqual(expect.objectContaining({ type: "warning", message: "step: scenario owns the emulator until Stop" }));
    f.session.handle({ type: "scenario_stop" });
    expect(f.events).toContainEqual({ type: "host_drives", ethernet: true, epoch: 1, driven: { 2: "high" }, analog: { 0: 1650 } });
    expect(f.events).toContainEqual(expect.objectContaining({ type: "scenario_stopped", tick: 4 }));
    expect(f.session.gate({ type: "step" })).toBe(false);
  });
  it("reports compile diagnostics without starting the bridge", async () => {
    const f = fixture({ status: "running" }, [], { ok: false, diagnostics: [{ message: "bad" }] });
    f.session.handle(run);
    await vi.waitFor(() => expect(f.events.some((event) => event.type === "scenario_compile_error")).toBe(true));
    expect(f.bridge.scenario_start).not.toHaveBeenCalled();
  });
  it("aborts after scenario_resume throws without touching the poisoned bridge again", async () => {
    const f = fixture({ status: "running", tick: 0 });
    const create = vi.fn(() => f.bridge);
    f.ctx.loadScenarioModule = async () => ({ create, compile: () => '{"ok":true}', types: () => "" });
    const resume = vi.fn((): string => { throw new RangeError("Maximum call stack size exceeded"); });
    f.bridge.scenario_resume = resume;
    const tick = vi.fn(() => { if (resume.mock.calls.length) throw new Error("recursive use of an object"); return 0; });
    f.bridge.current_tick = tick;
    f.bridge.scenario_start = vi.fn(() => { if (resume.mock.calls.length) throw new Error("recursive use of an object"); return '{"status":"running"}'; });
    const session = createScenarioSession(f.ctx);
    session.handle(run);
    await vi.waitFor(() => expect(f.scheduled).toHaveLength(1));
    const iteration = f.scheduled[0];
    expect(() => iteration()).not.toThrow();
    expect(f.events).toContainEqual({ type: "scenario_fatal", message: "RangeError: Maximum call stack size exceeded" });
    expect(f.scheduled).toHaveLength(0);
    expect(tick).toHaveBeenCalledTimes(1);
    session.handle(run);
    session.handle({ type: "scenario_stop" });
    expect(session.gate({ type: "step" })).toBe(true);
    expect(() => iteration()).not.toThrow();
    expect(create).toHaveBeenCalledTimes(1);
    expect(f.bridge.scenario_start).toHaveBeenCalledTimes(1);
    expect(resume).toHaveBeenCalledTimes(1);
    expect(f.events.filter((event) => event.type === "scenario_fatal")).toHaveLength(1);
  });
  it("aborts after scenario_stop throws without further bridge calls", async () => {
    const f = fixture({ status: "running", tick: 0 });
    f.bridge.scenario_stop = vi.fn(() => { throw new Error("stop failed"); });
    f.session.handle(run);
    await vi.waitFor(() => expect(f.scheduled).toHaveLength(1));
    expect(() => f.session.handle({ type: "scenario_stop" })).not.toThrow();
    expect(f.events).toContainEqual({ type: "scenario_fatal", message: "Error: stop failed" });
    expect(f.scheduled).toHaveLength(0);
    f.session.handle({ type: "scenario_stop" });
    expect(f.bridge.scenario_stop).toHaveBeenCalledTimes(1);
  });
  it("aborts after scenario_start throws without further bridge calls", async () => {
    const f = fixture({ status: "running", tick: 0 });
    f.bridge.scenario_start = vi.fn(() => { throw new Error("start failed"); });
    f.session.handle(run);
    await vi.waitFor(() => expect(f.events.some((event) => event.type === "scenario_fatal")).toBe(true));
    expect(f.events).toContainEqual({ type: "scenario_fatal", message: "Error: start failed" });
    expect(f.scheduled).toHaveLength(0);
    f.session.handle(run);
    expect(f.bridge.scenario_start).toHaveBeenCalledTimes(1);
  });
  it("frees a candidate if its firmware load throws, preserving the load error", async () => {
    const f = fixture({ status: "running" });
    f.bridge.load_elf = vi.fn(() => { throw new Error("load failed"); });
    f.bridge.free = vi.fn(() => { throw new Error("free failed"); });
    f.session.handle(run);
    await vi.waitFor(() => expect(f.events.some((event) => event.type === "scenario_fatal")).toBe(true));
    expect(f.bridge.free).toHaveBeenCalledOnce();
    expect(f.events).toContainEqual({ type: "scenario_fatal", message: "Error: load failed" });
  });
});
