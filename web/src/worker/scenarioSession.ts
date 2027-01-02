import { parseBootConfig } from "../boot/bootConfig";
import { Pacer } from "./speed-control";
import type { Scheduler } from "./scheduler";
import type { SpeedTarget } from "../session/protocol";
import type { WorkerCommand, WorkerEvent } from "./protocol";
import type { EmulatorBridgeLike, ScenarioBridgeLike, ScenarioModule } from "./emulator.worker";

const STATE_INTERVAL_MS = 50;

type ScenarioCommand = Extract<WorkerCommand, { type: "scenario_run" | "scenario_stop" | "scenario_compile" | "scenario_types" }>;

export interface ScenarioSessionContext {
  post: (event: WorkerEvent) => void;
  loadScenarioModule?: () => Promise<ScenarioModule>;
  now: () => number;
  get emu(): EmulatorBridgeLike | null;
  set emu(value: EmulatorBridgeLike | null);
  get board(): string;
  get generation(): number;
  set generation(value: number);
  get lastGoodElf(): Uint8Array | null;
  get bootRomBytes(): Uint8Array | null;
  postBootConfig(): void;
  postBusComponents(): void;
  resetWarningCursor(): void;
  pollMmioWarnings(): void;
  get running(): boolean;
  get timerId(): ReturnType<typeof setTimeout> | null;
  set timerId(value: ReturnType<typeof setTimeout> | null);
  get targetSpeed(): SpeedTarget;
  get cachedSysClkHz(): number;
  get lastStateWallTime(): number;
  set lastStateWallTime(value: number);
  get zeroDelayScheduler(): Scheduler;
  get debugSnapshotSubscribed(): boolean;
  stopScheduling(): void;
  drainUart(): void;
  drainRtt(): void;
  readState(): {
    tick: number; ledOn: boolean | undefined;
    ledMask?: number;
    ledRgb: { r: boolean; g: boolean; b: boolean } | undefined;
    halted: boolean; haltReason: string | undefined;
    gpio: import("../session/protocol").GpioSnapshot | undefined;
  };
  emitDebugSnapshotNow(): void;
  maybeEmitDebugSnapshot(now: number): void;
  postPausedState(): void;
  clearPendingUartRx(): void;
  discardAllUartTx(): void;
}

export function createScenarioSession(ctx: ScenarioSessionContext) {
  let scenarioBridge: ScenarioBridgeLike | null = null;
  let scenarioModulePromise: Promise<ScenarioModule> | null = null;
  let fatal = false;
  let scenarioRunning = false;
  let scenarioLoadingGeneration: number | null = null;
  let scenarioGeneration = 0;
  let scenarioBatchSize = 10_000;
  const pacer = new Pacer();
  const scenarioError = (message: string, epoch = ctx.generation) => {
    ctx.post({ type: "scenario_error", epoch, message });
  };
  function moduleOnce(): Promise<ScenarioModule> {
    if (!ctx.loadScenarioModule) {
      return Promise.reject(new Error("scenario module unavailable"));
    }
    if (!scenarioModulePromise) {
      scenarioModulePromise = ctx.loadScenarioModule().catch((error) => {
        scenarioModulePromise = null;
        throw error;
      });
    }
    return scenarioModulePromise;
  }
  function abortScenario(error: unknown) {
    if (fatal) return;
    fatal = true;
    ++scenarioGeneration;
    scenarioLoadingGeneration = null;
    scenarioRunning = false;
    ctx.stopScheduling();
    ctx.post({ type: "scenario_fatal", message: String(error) });
  }
  function postHostDrives() {
    if (scenarioBridge) ctx.post({ type: "host_drives", ethernet: scenarioBridge.ethernet_cable?.() ?? false, epoch: ctx.generation, driven: JSON.parse(scenarioBridge.host_gpio_drives_json()), analog: JSON.parse(scenarioBridge.host_adc_inputs_json?.() ?? "{}") });
  }
  function finishScenario(result: Record<string, unknown>) {
    scenarioRunning = false;
    ctx.stopScheduling();
    ctx.drainUart();
    ctx.drainRtt();
    ctx.pollMmioWarnings();
    postHostDrives();
    ctx.postBusComponents();
    ctx.post({
      type: "scenario_done",
      epoch: ctx.generation,
      passed: result.passed === true,
      tick: Number(result.tick),
      outcome: result.outcome,
      text: String(result.text ?? ""),
      log: Array.isArray(result.log) ? result.log : [],
    });
    ctx.post({
      type: "state",
      ...ctx.readState(),
      running: false,
      speed: undefined,
      targetSpeed: ctx.targetSpeed,
    });
    if (ctx.debugSnapshotSubscribed) {
      ctx.emitDebugSnapshotNow();
    }
  }

  function scenarioIteration() {
    if (!scenarioRunning || !scenarioBridge || !ctx.emu) {
      return;
    }
    const before = ctx.now();
    try {
      const previousTick = ctx.emu.current_tick();
      const result = JSON.parse(
        scenarioBridge.scenario_resume(scenarioBatchSize),
      ) as Record<string, unknown>;
      ctx.pollMmioWarnings();
      if (result.status === "done") {
        finishScenario(result);
        return;
      }
      if (result.status !== "running") {
        throw new Error(`unexpected scenario status ${String(result.status)}`);
      }
      const after = ctx.now();
      const tick = Number(result.tick);
      if (after - ctx.lastStateWallTime >= STATE_INTERVAL_MS) {
        ctx.drainUart();
        ctx.drainRtt();
        ctx.post({ type: "scenario_progress", epoch: ctx.generation, tick });
        ctx.postBusComponents();
        ctx.post({
          type: "state",
          ...ctx.readState(),
          running: false,
          speed: undefined,
          targetSpeed: ctx.targetSpeed,
        });
        ctx.lastStateWallTime = after;
      }
      ctx.maybeEmitDebugSnapshot(after);
      const next = pacer.next(before, after, {
        ticksExecuted: tick - previousTick,
        sysClkHz: ctx.cachedSysClkHz,
        targetSpeed: ctx.targetSpeed,
        currentBatchSize: scenarioBatchSize,
      });
      scenarioBatchSize = next.batchSize;
      if (next.sleepMs === 0 && ctx.targetSpeed === "unlimited") {
        ctx.zeroDelayScheduler.schedule(scenarioIteration);
      } else {
        ctx.timerId = setTimeout(scenarioIteration, next.sleepMs);
      }
    } catch (error) {
      abortScenario(error);
    }
  }

  async function startScenario(source: string, seed: string, limitTicks?: number) {
    if (fatal || scenarioRunning || scenarioLoadingGeneration !== null) {
      return;
    }
    if (!ctx.lastGoodElf || !ctx.emu) {
      scenarioError("No firmware loaded for scenario");
      return;
    }
    const generation = ++scenarioGeneration;
    scenarioLoadingGeneration = generation;
    try {
      const module = await moduleOnce();
      if (generation !== scenarioGeneration || !ctx.emu) {
        return;
      }
      // Rejected scripts must not reset the board, stop a free run or
      // clear the terminals, so compile before the transition.
      const compiled = JSON.parse(module.compile(source)) as {
        ok?: boolean;
        diagnostics?: unknown[];
      };
      if (compiled.ok !== true) {
        ctx.post({
          type: "scenario_compile_error",
          epoch: ctx.generation,
          diagnostics: Array.isArray(compiled.diagnostics) ? compiled.diagnostics : [],
        });
        return;
      }
      let candidate = scenarioBridge;
      if (!candidate) {
        candidate = module.create(ctx.board);
        try {
          const config = ctx.emu.config_json ? parseBootConfig(ctx.emu.config_json()) : { mmio: "strict", bootRom: null, components: [] };
          candidate.set_mmio_policy?.(config.mmio);
          if (config.components.length) candidate.set_components!(config.components.join("\n"));
          if (config.bootRom) {
            if (!ctx.bootRomBytes) throw new Error("Configured boot ROM bytes are unavailable for scenario reload.");
            candidate.set_boot_rom?.(ctx.bootRomBytes);
          }
          candidate.load_elf(ctx.lastGoodElf);
        } catch (error) {
          try { candidate.free(); } catch { /* The module may be poisoned. */ }
          abortScenario(error);
          return;
        }
      }
      ctx.stopScheduling();
      ctx.clearPendingUartRx();
      if (candidate !== ctx.emu) {
        const previous = ctx.emu;
        ctx.emu = candidate;
        scenarioBridge = candidate;
        previous.free();
      }
      // scenario_start reloads firmware; the transition begins a fresh UART generation.
      ctx.generation += 1;
      ctx.resetWarningCursor();
      ctx.postBootConfig();
      ctx.post({ type: "recording", epoch: ctx.generation, state: "invalid", reason: "a scenario ran; press Reset to record again" });
      ctx.discardAllUartTx();
      ctx.emu.drain_rtt_bytes();
      const result = JSON.parse(
        candidate.scenario_start(source, seed, limitTicks),
      ) as Record<string, unknown>;
      if (result.status === "compile_error") {
        ctx.post({
          type: "scenario_compile_error",
          epoch: ctx.generation,
          diagnostics: Array.isArray(result.diagnostics) ? result.diagnostics : [],
        });
        ctx.postPausedState();
      } else if (result.status === "done") {
        ctx.post({ type: "scenario_started", epoch: ctx.generation });
        finishScenario(result);
      } else if (result.status === "running") {
        scenarioRunning = true;
        scenarioBatchSize = 10_000;
        pacer.reset();
        ctx.lastStateWallTime = ctx.now();
        ctx.post({ type: "scenario_started", epoch: ctx.generation });
        ctx.postBusComponents();
        ctx.post({
          type: "state",
          ...ctx.readState(),
          running: false,
          speed: undefined,
          targetSpeed: ctx.targetSpeed,
        });
        ctx.zeroDelayScheduler.schedule(scenarioIteration);
      } else {
        throw new Error(`unexpected scenario status ${String(result.status)}`);
      }
    } catch (error) {
      if (generation === scenarioGeneration) {
        if (scenarioBridge && ctx.emu === scenarioBridge) {
          abortScenario(error);
        } else {
          scenarioError(String(error));
        }
        if (!ctx.running && ctx.emu !== scenarioBridge) {
          ctx.postPausedState();
        }
      }
    } finally {
      if (scenarioLoadingGeneration === generation) {
        scenarioLoadingGeneration = null;
      }
    }
  }

  function gate(cmd: WorkerCommand): boolean {
    if (fatal) return true;
    if (scenarioRunning && (cmd.type === "prepare_project" || cmd.type === "load_project")) { ctx.post({type:"project_failed",message:"Stop the scenario first."}); return true; }
    if (scenarioRunning && (cmd.type === "set_boot_rom" || cmd.type === "clear_boot_rom" || cmd.type === "set_mmio_policy" || cmd.type === "set_components")) {
      ctx.post({ type: "error", message: cmd.type === "set_components" ? "Stop the scenario before changing components." : "Stop the scenario before changing Boot & MMIO settings." });
      return true;
    }
    if (scenarioRunning && (cmd.type === "save_state" || cmd.type === "restore_state")) {
      ctx.post({ type: "state_error", requestId: cmd.type === "save_state" ? cmd.requestId : undefined, message: "scenario is running" });
      return true;
    }
    if (scenarioRunning && [
      "run", "pause", "step", "reset", "load_elf", "copy_uf2", "push_uart_rx", "usb_peer", "usb_cable", "usb_dtr", "usb_serial", "board_input", "scenario_run",
    ].includes(cmd.type)) {
      ctx.post({ type: "warning", epoch: ctx.generation,
        message: `${cmd.type}: scenario owns the emulator until Stop` });
      return true;
    }
    return false;
  }

  function handle(cmd: ScenarioCommand): void {
    if (fatal) return;
    switch (cmd.type) {
      case "scenario_run": {
        void startScenario(cmd.source, cmd.seed, cmd.limitTicks);
        break;
      }
    case "scenario_stop": {
        ++scenarioGeneration;
        scenarioLoadingGeneration = null;
        if (scenarioRunning && scenarioBridge) {
          try {
            const result = JSON.parse(scenarioBridge.scenario_stop()) as { tick?: number };
            scenarioRunning = false;
            ctx.stopScheduling();
            ctx.drainUart();
            ctx.drainRtt();
            postHostDrives();
            ctx.post({
              type: "scenario_stopped",
              epoch: ctx.generation,
              tick: result.tick ?? ctx.emu!.current_tick(),
            });
            ctx.postPausedState();
          } catch (error) {
            abortScenario(error);
          }
        }
        break;
      }
    case "scenario_compile": {
        const requestEpoch = ctx.generation;
        void moduleOnce()
          .then((module) => {
            const result = JSON.parse(module.compile(cmd.source)) as {
              diagnostics?: unknown[];
            };
            ctx.post({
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
        const requestEpoch = ctx.generation;
        void moduleOnce()
          .then((module) => ctx.post({
            type: "scenario_types",
            epoch: requestEpoch,
            dts: module.types(ctx.board),
          }))
          .catch((error) => scenarioError(String(error), requestEpoch));
        break;
      }
    }
  }
  return { gate, handle, detach: () => { scenarioBridge = null; }, invalidate: () => { ++scenarioGeneration; } };
}
