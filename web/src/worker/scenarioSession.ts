import { computeNextBatch } from "./speed-control";
import type { Scheduler } from "./scheduler";
import type { SpeedTarget, WorkerCommand, WorkerEvent } from "./protocol";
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
  get uartEpoch(): number;
  set uartEpoch(value: number);
  get lastGoodElf(): Uint8Array | null;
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
    ledRgb: { r: boolean; g: boolean; b: boolean } | undefined;
    halted: boolean; haltReason: string | undefined;
    gpio: import("./protocol").GpioSnapshot | undefined;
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
  let loadedModule: ScenarioModule | null = null;
  let scenarioRunning = false;
  let scenarioLoadingGeneration: number | null = null;
  let scenarioGeneration = 0;
  let scenarioBatchSize = 10_000;
  const scenarioError = (message: string, epoch = ctx.uartEpoch) => {
    ctx.post({ type: "scenario_error", epoch, message });
  };
  function moduleOnce(): Promise<ScenarioModule> {
    if (!ctx.loadScenarioModule) {
      return Promise.reject(new Error("scenario module unavailable"));
    }
    if (!scenarioModulePromise) {
      scenarioModulePromise = ctx.loadScenarioModule().then((module) => {
        loadedModule = module;
        return module;
      }).catch((error) => {
        scenarioModulePromise = null;
        throw error;
      });
    }
    return scenarioModulePromise;
  }
  function recoverBridge(error: unknown) {
    scenarioRunning = false;
    ctx.stopScheduling();
    if (!loadedModule || !ctx.lastGoodElf) {
      scenarioError(String(error));
      return;
    }
    try {
      const fresh = loadedModule.create(ctx.board);
      fresh.load_elf(ctx.lastGoodElf);
      ctx.emu = fresh;
      scenarioBridge = fresh;
      ctx.uartEpoch += 1;
      ctx.clearPendingUartRx();
      ctx.discardAllUartTx();
      scenarioError(String(error));
      ctx.postPausedState();
    } catch (recoveryError) {
      ctx.emu = null;
      scenarioBridge = null;
      scenarioError(String(recoveryError));
    }
  }
  function finishScenario(result: Record<string, unknown>) {
    scenarioRunning = false;
    ctx.stopScheduling();
    ctx.drainUart();
    ctx.drainRtt();
    ctx.post({
      type: "scenario_done",
      epoch: ctx.uartEpoch,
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
        ctx.post({ type: "scenario_progress", epoch: ctx.uartEpoch, tick });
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
      const next = computeNextBatch({
        wallElapsedMs: after - before,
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
      recoverBridge(error);
    }
  }

  async function startScenario(source: string, seed: string, limitTicks?: number) {
    if (scenarioRunning || scenarioLoadingGeneration !== null) {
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
          epoch: ctx.uartEpoch,
          diagnostics: Array.isArray(compiled.diagnostics) ? compiled.diagnostics : [],
        });
        return;
      }
      let candidate = scenarioBridge;
      if (!candidate) {
        candidate = module.create(ctx.board);
        candidate.load_elf(ctx.lastGoodElf);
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
      ctx.uartEpoch += 1;
      ctx.discardAllUartTx();
      ctx.emu.drain_rtt_string();
      const result = JSON.parse(
        candidate.scenario_start(source, seed, limitTicks),
      ) as Record<string, unknown>;
      if (result.status === "compile_error") {
        ctx.post({
          type: "scenario_compile_error",
          epoch: ctx.uartEpoch,
          diagnostics: Array.isArray(result.diagnostics) ? result.diagnostics : [],
        });
        ctx.postPausedState();
      } else if (result.status === "done") {
        ctx.post({ type: "scenario_started", epoch: ctx.uartEpoch });
        finishScenario(result);
      } else if (result.status === "running") {
        scenarioRunning = true;
        scenarioBatchSize = 10_000;
        ctx.lastStateWallTime = ctx.now();
        ctx.post({ type: "scenario_started", epoch: ctx.uartEpoch });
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
          recoverBridge(error);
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
    if (scenarioRunning && [
      "run", "pause", "step", "reset", "load_elf", "push_uart_rx", "scenario_run",
    ].includes(cmd.type)) {
      ctx.post({ type: "warning", epoch: ctx.uartEpoch,
        message: `${cmd.type}: scenario owns the emulator until Stop` });
      return true;
    }
    return false;
  }

  function handle(cmd: ScenarioCommand): void {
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
            ctx.post({
              type: "scenario_stopped",
              epoch: ctx.uartEpoch,
              tick: result.tick ?? ctx.emu!.current_tick(),
            });
            ctx.postPausedState();
          } catch (error) {
            recoverBridge(error);
          }
        }
        break;
      }
    case "scenario_compile": {
        const requestEpoch = ctx.uartEpoch;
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
        const requestEpoch = ctx.uartEpoch;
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
  return { gate, handle, invalidate: () => { ++scenarioGeneration; } };
}
