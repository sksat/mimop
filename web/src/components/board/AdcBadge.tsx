export function AdcBadge({ millivolts, x, y, textAnchor = "end", fontSize = 8 }: {
  millivolts: number | undefined; x: number; y: number;
  textAnchor?: "start" | "end" | "middle"; fontSize?: number;
}) {
  if (millivolts === undefined) return null;
  return <text className="board-pin-badge board-adc-badge" x={x} y={y} textAnchor={textAnchor}
    dominantBaseline="middle" fontSize={fontSize} pointerEvents="none">{(millivolts / 1000).toFixed(3)}V</text>;
}
