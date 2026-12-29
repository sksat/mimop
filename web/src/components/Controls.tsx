import type { SpeedTarget } from "../worker/protocol";
import { SPEED_VALUES } from "../speed";
import type { RefObject } from "react";

interface ControlsProps {
  runRef?: RefObject<HTMLButtonElement | null>;
  running: boolean;
  scenarioRunning?: boolean;
  loaded: boolean;
  halted: boolean;
  haltReason?: string;
  tick: number;
  sysClkHz: number;
  speed: number | undefined;
  targetSpeed: SpeedTarget;
  onRun: () => void;
  onPause: () => void;
  onStep: () => void;
  onReset: () => void;
  resetAvailable?: boolean;
  loadInProgress?: boolean;
  onSetTargetSpeed: (target: SpeedTarget) => void;
  /**
   * UI-5 follow-up: the DebugDrawer toggle now lives here (next to Run /
   * Pause / Step) instead of its own toolbar bar so the primary
   * controls stay in one visual group.
   */
  debugDrawerOpen: boolean;
  onToggleDebugDrawer: () => void;
  showHint?: boolean;
}

const SPEED_OPTIONS = SPEED_VALUES.map((value) => ({
  value: String(value), label: value === "unlimited" ? "Unlimited" : `${value}x`,
}));

// TODO: sysClkHz will vary per board once clock configuration is emulated
function formatTime(ticks: number, sysClkHz: number): string {
  const seconds = ticks / sysClkHz;
  if (seconds < 1e-6) return `${(seconds * 1e9).toFixed(0)} ns`;
  if (seconds < 1e-3) return `${(seconds * 1e6).toFixed(1)} µs`;
  if (seconds < 1) return `${(seconds * 1e3).toFixed(2)} ms`;
  return `${seconds.toFixed(3)} s`;
}

function formatSpeed(speed: number): string {
  if (speed >= 1) return `${speed.toFixed(1)}x`;
  if (speed >= 0.01) return `${(speed * 100).toFixed(1)}%`;
  if (speed >= 0.0001) return `${(speed * 100).toFixed(3)}%`;
  return `${speed.toExponential(1)}x`;
}

function controlHint(halted: boolean, haltReason?: string): string {
  if (!halted) return "Load firmware to enable Run and Step";
  const detail = haltReason ? `: ${haltReason}` : "";
  return `Halted${detail}. Reset or load another firmware to continue.`;
}

export function Controls({
  runRef,
  running,
  scenarioRunning = false,
  loaded,
  halted,
  haltReason,
  tick,
  sysClkHz,
  speed,
  targetSpeed,
  onRun,
  onPause,
  onStep,
  onReset,
  resetAvailable = true,
  loadInProgress = false,
  onSetTargetSpeed,
  debugDrawerOpen,
  onToggleDebugDrawer,
  showHint = true,
}: ControlsProps) {
  const selectValue =
    targetSpeed === "unlimited" ? "unlimited" : String(targetSpeed);

  // A pending load (file read, sample fetch, worker load) would replace
  // the firmware right after a Run/Step, so they wait for it too.
  const runStepBlocked = !loaded || halted || loadInProgress || scenarioRunning;

  return (
    <div className="controls-strip">
      <div className="control-buttons">
        {running ? (
          <button className="btn btn-pause" onClick={onPause} disabled={scenarioRunning}>
            Pause
          </button>
        ) : (
          <button
            ref={runRef}
            className="btn btn-run"
            onClick={onRun}
            disabled={runStepBlocked}
            aria-describedby={runStepBlocked ? "run-step-hint" : undefined}
          >
            Run
          </button>
        )}
        <button
          className="btn"
          onClick={onStep}
          disabled={runStepBlocked || running}
          aria-describedby={runStepBlocked ? "run-step-hint" : undefined}
        >
          Step
        </button>
        <button
          className="btn"
          onClick={() => {
            if (loaded && resetAvailable && !loadInProgress && !scenarioRunning) onReset();
          }}
          aria-disabled={!loaded || !resetAvailable || loadInProgress || scenarioRunning}
          title={!resetAvailable ? "Load matching firmware to enable Reset" : undefined}
        >
          Reset
        </button>
      </div>
      <label className="speed-field">
        <span>Speed</span>
        <select
          className="speed-select"
          value={selectValue}
          onChange={(e) => {
            const v = e.target.value;
            onSetTargetSpeed(v === "unlimited" ? "unlimited" : Number(v));
          }}
        >
          {SPEED_OPTIONS.map((opt) => (
            <option key={opt.value} value={opt.value}>
              {opt.label}
            </option>
          ))}
        </select>
      </label>
      {showHint && (!loaded || halted) && (
        <p id="run-step-hint" className="control-hint">
          {controlHint(halted, haltReason)}
        </p>
      )}
      <div className="tick-display">
        <span className="tick-count">
          <span className="tick-value">{tick.toLocaleString()}</span> ticks (
          <span className="tick-value">{formatTime(tick, sysClkHz)}</span>)
        </span>{" "}
        {speed !== undefined && (
          <span className="tick-speed">
            <span className="tick-value">{formatSpeed(speed)}</span> realtime
          </span>
        )}
      </div>
      <button
        type="button"
        className="btn debug-drawer-toggle"
        onClick={onToggleDebugDrawer}
        aria-expanded={debugDrawerOpen}
      >
        Debug
      </button>
    </div>
  );
}
