interface ControlsProps {
  running: boolean;
  loaded: boolean;
  halted: boolean;
  tick: number;
  sysClkHz: number;
  speed: number | undefined;
  onRun: () => void;
  onPause: () => void;
  onStep: () => void;
}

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
  if (speed >= 0.001) return `${(speed * 1000).toFixed(1)}‰`;
  return `${speed.toExponential(1)}x`;
}

export function Controls({
  running,
  loaded,
  halted,
  tick,
  sysClkHz,
  speed,
  onRun,
  onPause,
  onStep,
}: ControlsProps) {
  return (
    <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
      {running ? (
        <button onClick={onPause}>Pause</button>
      ) : (
        <button onClick={onRun} disabled={!loaded || halted}>
          Run
        </button>
      )}
      <button onClick={onStep} disabled={!loaded || running || halted}>
        Step
      </button>
      <span style={{ fontFamily: "monospace", marginLeft: 8 }}>
        {tick.toLocaleString()} ticks ({formatTime(tick, sysClkHz)})
        {speed !== undefined && (
          <span style={{ color: "#888", marginLeft: 8 }}>
            {formatSpeed(speed)} realtime
          </span>
        )}
      </span>
    </div>
  );
}
