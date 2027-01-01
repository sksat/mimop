import type { GpioState } from "./pinState";
import { edgeBoards, edgePins } from "./generatedPins";
import type { BoardInput } from "./pinInput";
import { BoardRenderer, type BoardConfig } from "./Renderer";

type EdgeBoardId = keyof typeof edgeBoards;

const drawings = import.meta.glob<string>("./assets/edge/*.svg", { eager: true, query: "?raw", import: "default" });

// One millimetre is ten units. The names take a column on each side.
const SCALE = 10;
const LABEL = 21;
const FONT = 14;
const MARGIN = 4;

function build(id: EdgeBoardId): Omit<BoardConfig, "art"> & { names: number; top: number } {
  const { name, width, height, rows, led, buttons } = edgeBoards[id];
  const pins = edgePins[id];
  const longest = Math.max(...[...pins.leftPins, ...pins.rightPins].map(({ label }) => label.length));
  const column = Math.max(70, longest * FONT * 0.62 + 30);
  const names = MARGIN + column + 6;
  const top = MARGIN + (edgeBoards[id].overhang ?? 0) * SCALE;
  const y = (side: readonly number[]) => side.map(at => top + at * SCALE);
  const reset = buttons.find(button => button.name === "RESET");
  return {
    ...pins,
    bottomPins: [],
    artId: id,
    names,
    top,
    boardBadge: <div className="board-badge">{name}</div>,
    resetBox: reset && [names + reset.at.x * SCALE, top + reset.at.y * SCALE, reset.size.width * SCALE, reset.size.height * SCALE],
    ledLabel: `${led} LED`,
    pinLayout: {
      viewBox: `0 0 ${width * SCALE + 2 * names} ${top + height * SCALE + MARGIN}`,
      startY: 0,
      spacing: 0,
      left: { x: MARGIN, width: column, rows: y(rows.left) },
      right: { x: names + width * SCALE + 6, width: column, rows: y(rows.right) },
      fontSize: FONT,
      labelHeight: LABEL,
      showPinNumbers: true,
    },
  };
}

const configs = Object.fromEntries(Object.keys(edgeBoards).map(id => [id, build(id as EdgeBoardId)]));

/** A board with a row of pins along each long edge, drawn from its board.toml and board.svg. */
export function EdgeBoard({ id, ...props }: {
  id: EdgeBoardId;
  ledOn: boolean | undefined;
  gpio?: GpioState;
  input?: BoardInput;
}) {
  const { names, top, ...config } = configs[id];
  const art = (
    <svg viewBox={config.pinLayout.viewBox}>
      <g transform={`translate(${names} ${top}) scale(${SCALE})`}>
        <g dangerouslySetInnerHTML={{ __html: drawings[`./assets/edge/${id}.svg`].replace(/^<svg[^>]*>|<\/svg>\s*$/g, "") }} />
        {props.ledOn && edgeBoards[id].leds.map(({ index, color, at }) => (
          <g key={index} fill={color} data-led={index}>
            <circle cx={at.x} cy={at.y} r="2.4" opacity="0.18" />
            <circle cx={at.x} cy={at.y} r="1.5" opacity="0.35" />
            <rect x={at.x - 0.4} y={at.y - 0.45} width="0.8" height="0.9" fill="#fff2cc" stroke={color} strokeWidth="0.2" />
          </g>
        ))}
      </g>
    </svg>
  );
  return <BoardRenderer {...props} config={{ ...config, art }} />;
}
