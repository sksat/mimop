interface PinBadgeProps {
  level: "high" | "low" | undefined;
  x: number;
  y: number;
  textAnchor: "start" | "middle" | "end";
  dominantBaseline?: "middle";
  fontSize: number;
}

export function PinBadge({ level, ...position }: PinBadgeProps) {
  return level ? <text className="board-pin-badge" {...position}>{level === "high" ? "H" : "L"}</text> : null;
}
