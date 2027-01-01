import { UsbSocket } from "./UsbSocket";
import type { CSSProperties } from "react";
import type { GpioState } from "./pinState";
import { LedStatus } from "./BoardParts";
import { Nucleo144Art, type JackProps } from "./Nucleo144Art";
import { Header, Silk } from "./nucleoArt";
import { NucleoFrame, NucleoPinNames } from "./NucleoPinout";
import { headersFor, MB1364 } from "./nucleo144";
import type { BoardInput } from "./pinInput";

interface Props {
  jack?: JackProps;
  id?: keyof typeof MB1364;
  ledMask?: number;
  gpio?: GpioState;
  input?: BoardInput;
}

const light = { green: "#74ef73", yellow: "#ffdd44", red: "#ff605b" };
// First pins in millimetres (UM2407 Rev 6 Figure 6).
const morphoHeaders = [
  ["CN11", 3.3, 31.8], ["CN12", 64.2, 31.8],
] as const;
const zioHeaders = [
  ["CN8", 10.9, 41.9], ["CN9", 10.9, 64.8],
  ["CN7", 56.6, 32.8], ["CN10", 56.6, 59.7],
] as const;

const SCALE = 7.8;
const LEFT = 7;
const TOP = 16;
const PITCH = 2.54 * SCALE;
const NAME_WIDTH = 89;
const GAP = 11;

export function Nucleo144Board({ jack, id = "nucleo-h743zi2", ledMask = 0, gpio, input }: Props) {
  const board = MB1364[id];
  const connectors = headersFor(id);
  const on = (i: number) => Boolean(ledMask & (1 << i));
  return (
    <NucleoFrame id={id} boardName={board.boardName} views={["Zio", "morpho"]} input={input}
      leds={board.leds.map(({ label, color }, i) => <LedStatus key={label} label={label} on={on(i)} color={light[color]} />)}>
      {(view) => (
        <svg viewBox={view === "morpho" ? "-70 0 700 1190" : "-12 0 584 1190"} className="nucleo-144"
          style={{ "--pcb": "#f2f5fa", "--silk": "#1d3f86" } as CSSProperties} role="group" aria-label={`${board.boardName} board`}>
          <g transform={`translate(${LEFT} ${TOP}) scale(${SCALE})`}>
            <Nucleo144Art jack={jack} {...board} on={on} />
            {/* UM2407 Rev 6, Fig. 6. Only USER USB reaches the MCU. */}
            <UsbSocket input={input} box={[21, 134.9, 7.8, 6]} angle={180} />
            {morphoHeaders.map(([name, x, y]) => <Header key={name} x={x} y={y} cols={2} rows={connectors[name].length / 2} kind="pads" />)}
            {zioHeaders.map(([name, x, y]) => <Header key={name} x={x} y={y} cols={2} rows={connectors[name].length / 2} kind="female" />)}
            {morphoHeaders.map(([name, x, y]) => <Silk className="pin-silk" key={name} x={x + 1.27} y={y - 1.7}>{name}</Silk>)}
            {zioHeaders.map(([name, x, y]) => <Silk className="pin-silk" key={name} x={x < 35 ? x + 6 : x - 3.4} y={y + 0.5}>{name}</Silk>)}
          </g>
          {view && <g className="pico-board-labels">
            {(view === "morpho" ? morphoHeaders : zioHeaders).map(([name, x, y]) => {
              const left = LEFT + x * SCALE - GAP - NAME_WIDTH;
              const right = LEFT + (x + 2.54) * SCALE + GAP;
              const top = TOP + y * SCALE;
              // The Zio captions go over the inner names, clear of the hole above CN7.
              const captionX = view === "morpho" ? (left + right + NAME_WIDTH) / 2 : (x < 35 ? right : left) + NAME_WIDTH / 2;
              return <NucleoPinNames key={name} name={name} half={x < 35 ? "left" : "right"} pins={connectors[name]} buttonGpio={board.buttonGpio}
                columns={[{ x: left }, { x: right }]} width={NAME_WIDTH} top={top} pitch={PITCH} height={18.4} fontSize={19.5}
                caption={[captionX, top - 13]} gpio={gpio} input={input} />;
            })}
          </g>}
        </svg>
      )}
    </NucleoFrame>
  );
}
