import type { GpioState } from "./pinState";
import type { BoardInput } from "./pinInput";
import { LedStatus } from "./BoardParts";
import { NUCLEO64_PROFILES, nucleo64Headers } from "./nucleo64";
import { Nucleo64Art } from "./Nucleo64Art";
import { NUCLEO64_HEADERS, NUCLEO64_PLACE } from "./nucleo64Layout";
import { NucleoFrame, NucleoPinNames, type NameColumn } from "./NucleoPinout";

type HeaderName = keyof typeof NUCLEO64_HEADERS;
type HeaderNames = readonly { name: HeaderName; columns: readonly NameColumn[]; width: number; caption: readonly [number, number] }[];

const { x: LEFT, y: TOP, scale: SCALE } = NUCLEO64_PLACE;
const PITCH = 2.54 * SCALE;
const pinX = (name: HeaderName, column = 0) => LEFT + (NUCLEO64_HEADERS[name].x + column * 2.54) * SCALE;
const pinY = (name: HeaderName, row = 0) => TOP + NUCLEO64_HEADERS[name].y * SCALE + row * PITCH;

const OUTER = 46;
const INNER = 60;
const leftInner = pinX("CN6") + 10;
// The right-hand names stop short of LD2, which has to stay visible.
const rightInner = pinX("CN5") - 10 - INNER;
// CN5 is half a pitch off CN10. The shared names go by CN5, as in UM1724 Figure 18.
const cn10InnerRows = Array.from({ length: NUCLEO64_HEADERS.CN10.rows }, (_, row) =>
  row <= NUCLEO64_HEADERS.CN5.rows ? pinY("CN5", row - 1) : pinY("CN10", row));

const VIEWS: Record<"morpho" | "Arduino", HeaderNames> = {
  morpho: [
    { name: "CN7", width: INNER, caption: [pinX("CN7", 0.5), pinY("CN7") - 10], columns: [
      { x: pinX("CN7") - 10 - OUTER, width: OUTER },
      { x: leftInner, line: [pinX("CN7", 1), pinX("CN6"), leftInner] },
    ] },
    { name: "CN10", width: INNER, caption: [pinX("CN10", 0.5), pinY("CN10") - 10], columns: [
      { x: rightInner, rows: cn10InnerRows, line: [pinX("CN10"), pinX("CN5"), rightInner + INNER] },
      { x: pinX("CN10", 1) + 10, width: OUTER },
    ] },
  ],
  Arduino: [
    { name: "CN6", columns: [{ x: leftInner }], width: INNER, caption: [leftInner + INNER / 2, pinY("CN6") - 9] },
    { name: "CN8", columns: [{ x: leftInner }], width: INNER, caption: [leftInner + INNER / 2, pinY("CN8") - 9] },
    { name: "CN5", columns: [{ x: rightInner }], width: INNER, caption: [rightInner + INNER / 2, pinY("CN5") - 9] },
    { name: "CN9", columns: [{ x: rightInner }], width: INNER, caption: [rightInner + INNER / 2, pinY("CN9", 7) + 15.5] },
  ],
};

export interface Nucleo64BoardProps {
  ledOn: boolean | undefined;
  gpio?: GpioState;
  input?: BoardInput;
}

export function Nucleo64Board({ board, ledOn, gpio, input }: Nucleo64BoardProps & { board: keyof typeof NUCLEO64_PROFILES }) {
  const profile = NUCLEO64_PROFILES[board];
  const headers = nucleo64Headers(profile);
  return (
    <NucleoFrame id={board} boardName={profile.boardName} views={["morpho", "Arduino"]} input={input}
      leds={ledOn !== undefined && <LedStatus label={profile.ledLabel} on={ledOn} />}>
      {(view) => (
        <Nucleo64Art profile={profile} on={ledOn === true}>
          {view && <g className="pico-board-labels">
            {VIEWS[view].map((place) => (
              <NucleoPinNames key={place.name} {...place} half={NUCLEO64_HEADERS[place.name].x < 35 ? "left" : "right"} pins={headers[place.name]} buttonGpio={profile.buttonGpio}
                top={pinY(place.name)}
                pitch={PITCH} height={13.3} fontSize={13} gpio={gpio} input={input} />
            ))}
          </g>}
        </Nucleo64Art>
      )}
    </NucleoFrame>
  );
}
