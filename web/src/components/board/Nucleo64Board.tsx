import type { GpioSnapshot } from "../../worker/protocol";
import type { BoardInputProps } from "./pinInput";
import { LedStatus } from "./BoardParts";
import { NUCLEO64_PROFILES, nucleo64Headers } from "./nucleo64";
import { Nucleo64Art } from "./Nucleo64Art";
import { NUCLEO64_HEADERS, NUCLEO64_PLACE } from "./nucleo64Layout";
import { NucleoFrame, NucleoPinNames } from "./NucleoPinout";

type HeaderNames = readonly { name: keyof typeof NUCLEO64_HEADERS; columns: readonly number[]; width: number; caption: readonly [number, number] }[];

// The right-hand names stop short of LD2, which has to stay visible.
const VIEWS: Record<"morpho" | "Arduino", HeaderNames> = {
  morpho: [
    { name: "CN7", columns: [2, 64], width: 60, caption: [63, 464] },
    { name: "CN10", columns: [276, 338], width: 60, caption: [337, 464] },
  ],
  Arduino: [
    { name: "CN6", columns: [75], width: 51, caption: [92, 239] },
    { name: "CN8", columns: [75], width: 51, caption: [92, 464] },
    { name: "CN5", columns: [264], width: 61, caption: [294, 190] },
    { name: "CN9", columns: [264], width: 61, caption: [294, 464] },
  ],
};
const PITCH = 2.54 * NUCLEO64_PLACE.scale;

export interface Nucleo64BoardProps {
  ledOn: boolean | undefined;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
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
              <NucleoPinNames key={place.name} {...place} pins={headers[place.name]} buttonGpio={profile.buttonGpio}
                top={NUCLEO64_PLACE.y + NUCLEO64_HEADERS[place.name].y * NUCLEO64_PLACE.scale}
                pitch={PITCH} height={13.3} fontSize={12.5} gpio={gpio} input={input} />
            ))}
          </g>}
        </Nucleo64Art>
      )}
    </NucleoFrame>
  );
}
