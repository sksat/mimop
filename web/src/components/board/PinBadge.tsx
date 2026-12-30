interface PinBadgeProps {
  level?: "high" | "low";
  millivolts?: number;
  x: number;
  y: number;
  height: number;
  side: "left" | "right";
}

export function PinBadge({ level, millivolts, x, y, height, side }: PinBadgeProps) {
  const voltage = millivolts === undefined ? "" : `${millivolts / 1000} V`;
  const label = [level && (level === "high" ? "High" : "Low"), voltage].filter(Boolean).join(" ");
  if (!label) return null;
  const font = height * Math.min(0.84, 7 / label.length);
  const width = font * 0.62 * label.length + height * 0.42;
  const dir = side === "left" ? -1 : 1;
  const arrow = height * 0.35;
  const center = dir * (width / 2 + arrow);
  return <g transform={`translate(${x} ${y})`} className="board-pin-badge" aria-hidden="true">
    <path d={`M0 0 L${dir * arrow} ${-arrow} v${2 * arrow}Z`} fill="var(--drive)" />
    <rect x={center - width / 2} y={-height * 0.46} width={width} height={height * 0.92}
      rx={height * 0.16} stroke="var(--drive)" strokeWidth={height * 0.08}
      fill={level === "low" ? "var(--drive-weak)" : "var(--drive)"} />
    <text className={voltage ? "board-adc-badge" : undefined} x={center} dominantBaseline="central"
      textAnchor="middle" fontFamily="monospace" fontSize={font}
      fill={level === "low" ? "var(--drive)" : "var(--drive-fg)"}>{label}</text>
  </g>;
}
