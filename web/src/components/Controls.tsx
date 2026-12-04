import type { SpeedTarget } from "../worker/protocol";

interface ControlsProps {
  running: boolean;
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
  onSetTargetSpeed: (target: SpeedTarget) => void;
  /**
   * UI-5 follow-up: the DebugDrawer toggle now lives here (next to Run /
   * Pause / Step) instead of its own toolbar bar so the primary
   * controls stay in one visual group.
   */
  debugDrawerOpen: boolean;
  onToggleDebugDrawer: () => void;
}

const SPEED_OPTIONS: { label: string; value: string }[] = [
  { label: "0.1x", value: "0.1" },
  { label: "0.5x", value: "0.5" },
  { label: "1x", value: "1" },
  { label: "2x", value: "2" },
  { label: "Unlimited", value: "unlimited" },
];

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

export function Controls({
  running,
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
  onSetTargetSpeed,
  debugDrawerOpen,
  onToggleDebugDrawer,
}: ControlsProps) {
  const selectValue = targetSpeed === "unlimited" ? "unlimited" : String(targetSpeed);

  return (
    <div className="panel" style={{ display: "flex", flexDirection: "column", gap: 12 }}>
      <div className="panel-label">Emulator</div>
      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        {running ? (
          <button className="btn btn-pause" onClick={onPause}>
            Pause
          </button>
        ) : (
          <button
            className="btn btn-run"
            onClick={onRun}
            disabled={!loaded || halted}
            aria-describedby={!loaded || halted ? "run-step-hint" : undefined}
          >
            Run
          </button>
        )}
        <button
          className="btn"
          onClick={onStep}
          disabled={!loaded || running || halted}
          aria-describedby={!loaded || halted ? "run-step-hint" : undefined}
        >
          Step
        </button>
        <button className="btn" onClick={onReset} disabled={!loaded}>Reset</button>
        <label style={{ display: "flex", alignItems: "center", gap: 4 }}>
          <span className="panel-label" style={{ margin: 0 }}>Speed:</span>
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
        <button
          type="button"
          className="btn debug-drawer-toggle"
          onClick={onToggleDebugDrawer}
          aria-expanded={debugDrawerOpen}
          style={{ marginLeft: "auto" }}
        >
          {debugDrawerOpen ? "Hide" : "Show"} Debug Snapshot
        </button>
      </div>
      {(!loaded || halted) && (
        <p id="run-step-hint" className="control-hint">
          {halted
            ? `Halted${haltReason ? `: ${haltReason}` : ""}. Reset or load another firmware to continue.`
            : "Load firmware to enable Run and Step"}
        </p>
      )}
      <div className="tick-display">
        <span className="tick-value">{tick.toLocaleString()}</span> ticks (
        {formatTime(tick, sysClkHz)})
        {speed !== undefined && (
          <span className="tick-speed" style={{ marginLeft: 8 }}>
            {formatSpeed(speed)} realtime
          </span>
        )}
      </div>
    </div>
  );
}
