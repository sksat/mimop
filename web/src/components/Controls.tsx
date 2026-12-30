import { Icon } from "./Icon";
import { formatTime } from "./time";
import type { SpeedTarget } from "../session/protocol";
import { SPEED_VALUES } from "../speed";
import type { RefObject } from "react";

interface ControlsProps {
  runReason?: string;
  speedReason?: string;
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
  showHint?: boolean;
}

const SPEED_OPTIONS = SPEED_VALUES.map((value) => ({
  value: String(value), label: value === "unlimited" ? "Max" : `${value}x`,
}));

/** In the unit of the selectable speeds, for a direct comparison. */
function formatSpeed(speed: number): string {
  if (speed >= 10) return `${speed.toFixed(0)}x`;
  if (speed >= 1) return `${speed.toFixed(1)}x`;
  if (speed >= 0.1) return `${speed.toFixed(2)}x`;
  if (speed >= 0.0001) return `${Number(speed.toPrecision(2))}x`;
  return `${speed.toExponential(0)}x`;
}

function controlHint(halted: boolean, haltReason?: string): string {
  if (!halted) return "Load firmware to enable Run and Step";
  const detail = haltReason ? `: ${haltReason}` : "";
  return `Halted${detail}. Reset or load another firmware to continue.`;
}

export function Controls({
  runRef, runReason, speedReason,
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
  showHint = true,
}: ControlsProps) {
  // A pending load (file read, sample fetch, worker load) would replace
  // the firmware right after a Run/Step, so they wait for it too.
  const runStepBlocked = !!runReason || !loaded || halted || loadInProgress || scenarioRunning;

  return (
    <div className="controls-strip">
      <div className="control-buttons">
        {running ? (
          <button ref={runRef} className="btn btn-pause" onClick={onPause} aria-description={runReason} disabled={!!runReason || scenarioRunning}>
            <Icon name="pause" /> Pause
          </button>
        ) : (
          <button
            ref={runRef}
            className="btn btn-run"
            onClick={onRun}
            disabled={runStepBlocked}
            aria-description={runReason} aria-describedby={!runReason && runStepBlocked ? "run-step-hint" : undefined}
          >
            <Icon name="run" /> Run
          </button>
        )}
        <button
          className="btn"
          onClick={onStep}
          disabled={runStepBlocked || running}
          aria-description={runReason} aria-describedby={!runReason && runStepBlocked ? "run-step-hint" : undefined}
        >
          <Icon name="step" /> Step
        </button>
        <button
          className="btn"
          onClick={() => {
            if (loaded && resetAvailable && !loadInProgress && !scenarioRunning) onReset();
          }}
          disabled={!!runReason} aria-description={runReason}
          aria-disabled={!!runReason || !loaded || !resetAvailable || loadInProgress || scenarioRunning}
          title={!resetAvailable ? "Load matching firmware to enable Reset" : undefined}
        >
          <Icon name="reset" /> Reset
        </button>
      </div>
      <SpeedPicker speed={speed} speedReason={speedReason} targetSpeed={targetSpeed} onSetTargetSpeed={onSetTargetSpeed} />
      {showHint && (!loaded || halted) && (
        <p id="run-step-hint" className="control-hint">
          {controlHint(halted, haltReason)}
        </p>
      )}
      <div className="tick-display">
        <span className="tick-count">
          <span className="tick-total"><span className="tick-value">{tick.toLocaleString()}</span> ticks</span><span className="tick-total"> (</span>
          <span className="tick-value">{formatTime(tick, sysClkHz)}</span><span className="tick-total">)</span>
        </span>
      </div>
    </div>
  );
}

export function SpeedPicker({ speed, speedReason, targetSpeed, onSetTargetSpeed }: Pick<ControlsProps, "speed" | "speedReason" | "targetSpeed" | "onSetTargetSpeed">) {
  const slow = speed !== undefined && targetSpeed !== "unlimited" && speed < targetSpeed * 0.95;
  return (
    <div className="speed-group">
      <label className="speed-field">
        <span className="visually-hidden">Speed</span>
        <select
          className="speed-select" disabled={!!speedReason} aria-description={speedReason}
          value={targetSpeed}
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
      <span className="speed-actual" data-slow={slow}
        title={slow ? "Actual speed. This computer cannot reach the selected speed." : "Actual speed"}>
        {speed !== undefined && <><span className="visually-hidden">Actual speed </span>{formatSpeed(speed)}</>}
      </span>
    </div>
  );
}
