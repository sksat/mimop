import type { GpioSnapshot } from "../../worker/protocol";
import { ArduinoUnoArt } from "./ArduinoUnoArt";
import { LEFT_ROWS, RIGHT_ROWS, UNO_HEIGHT, UNO_OVERHANG, UNO_WIDTH } from "./arduinoUno";
import type { BoardInputProps } from "./pinInput";
import { UNO_PINS } from "./pinTables";
import { BoardRenderer, type BoardConfig } from "./Renderer";

// The drawing fills the middle of a 400 unit wide view, between two columns of names.
const NAMES = 86;
const SCALE = (400 - 2 * NAMES) / UNO_WIDTH;
const HEIGHT = (UNO_HEIGHT + UNO_OVERHANG) * SCALE;
const rows = (heights: readonly number[]) => heights.map((y) => (y + UNO_OVERHANG) * SCALE);

const CONFIG: Omit<BoardConfig, "art"> = {
  ...UNO_PINS,
  bottomPins: [],
  artId: "arduino-uno",
  boardBadge: <div className="board-badge">Arduino UNO</div>,
  resetBox: [NAMES + 46.1 * SCALE, (3.4 + UNO_OVERHANG) * SCALE, 6.2 * SCALE, 6.2 * SCALE],
  ledLabel: "D13 LED",
  pinLayout: {
    viewBox: `0 0 400 ${HEIGHT}`,
    startY: 0,
    spacing: 0,
    left: { x: 4, width: NAMES - 8, rows: rows(LEFT_ROWS) },
    right: { x: 400 - NAMES + 4, width: NAMES - 8, rows: rows(RIGHT_ROWS) },
    fontSize: 8.6,
    labelHeight: 10,
    showPinNumbers: false,
  },
};

export function ArduinoUnoBoard(props: { ledOn: boolean | undefined; gpio?: GpioSnapshot; input?: BoardInputProps }) {
  const art = (
    <svg viewBox={CONFIG.pinLayout.viewBox}>
      <svg x={NAMES} y="0" width={400 - 2 * NAMES} height={HEIGHT} overflow="visible"
        viewBox={`0 0 ${UNO_WIDTH} ${UNO_HEIGHT + UNO_OVERHANG}`}>
        <g transform={`translate(0 ${UNO_OVERHANG})`}><ArduinoUnoArt ledOn={props.ledOn} /></g>
      </svg>
    </svg>
  );
  return <BoardRenderer {...props} config={{ ...CONFIG, art }} />;
}
