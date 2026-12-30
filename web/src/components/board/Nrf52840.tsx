import { UsbSocket } from "./UsbSocket";
import type { GpioSnapshot, LedRgb } from "../../session/protocol";
import { BOARD_ART_BUTTONS } from "../../boards";
import { BoardRenderer } from "./Renderer";
import { BoardButton } from "./BoardButton";
import { HeaderPin, LedStatus } from "./BoardParts";
import { NucleoFrame } from "./NucleoPinout";
import { headers, xiaoPins } from "./nrfPins";
import type { BoardInputProps } from "./pinInput";
import dk from "../../assets/board-nrf52840-dk.svg?url";
import xiao from "../../assets/board-xiao-nrf52840.svg?raw";

interface Props {
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

export function XiaoNrf({ ledRgb, gpio, input }: Props & { ledRgb?: LedRgb }) {
  const { r, g, b } = ledRgb ?? { r: false, g: false, b: false };
  const color = `rgb(${r ? 255 : 40},${g ? 255 : 40},${b ? 255 : 40})`;
  return <BoardRenderer ledOn={r || g || b} gpio={gpio} input={input} config={{
    ...xiaoPins, bottomPins: [], artId: "xiao-nrf52840", resetBox: [126, 41, 19, 37],
    usbBox: [200, 1, 100, 96],
    svgRaw: xiao, ledLabel: "RGB LED",
    ledSvgTransform: svg => svg.replace('fill="#443d39"', `style="fill:${color};filter:drop-shadow(0 0 5px ${color})"`),
    pinLayout: {
      viewBox: "0 0 400 268", startY: 58, spacing: 28.75,
      left: { x: 3, width: 92 }, right: { x: 305, width: 92 },
      fontSize: 16, labelHeight: 23, showPinNumbers: false,
    },
  }} />;
}

const switches = [
  ["B1", 66, 497], ["B2", 66, 546], ["B3", 22, 497], ["B4", 22, 546], ["RESET", 22, 364],
] as const;
const buttons = Object.values(BOARD_ART_BUTTONS["nrf52840-dk"]!);
const leds = [0, 1, 2, 3];

export function NrfDk({ ledMask = 0, gpio, input }: Props & { ledMask?: number }) {
  const on = (i: number) => Boolean(ledMask & (1 << i));
  return <NucleoFrame id="nrf52840-dk" boardName="nRF52840 DK" views={["GPIO", "Arduino"]} input={input}
    leds={leds.map(i => <LedStatus key={i} label={`LED${i + 1}`} on={on(i)} color="#62eb64" />)}>
    {view => <svg viewBox={view ? "-26 -4 352 642" : "0 -4 300 642"} role="group" aria-label="nRF52840 DK board">
      <image href={dk} y={-4} width={300} height={642} />
      <UsbSocket input={input} box={[4, 423, 34, 25]} angle={-90} />
      {switches.map(([action, x, y]) => <BoardButton key={action} action={action} input={input} box={[x-16, y-16, 32, 32]}><circle cx={x} cy={y} r={8} fill="#35353a" stroke="#787978" /></BoardButton>)}
      {leds.map(i => on(i) && <rect key={i} x={254 - 18 * (i >> 1)} y={521 + 29 * (i % 2)}
        width={8} height={8} fill="#75ff68" style={{ filter: "drop-shadow(0 0 5px #48ff39)" }} />)}
      {view && <g className="pico-board-labels">
        {headers.map(({ name, x, y, pins }) => {
          const rotated = name === "P24";
          return <g key={name} data-connector={name} transform={`translate(${x} ${y}) rotate(${rotated ? 90 : 0})`}>
            {pins.map(({ arduino, ...pin }, i) => {
              const left = rotated ? i % 2 === 0 : x < 150;
              const label = view === "Arduino" && arduino ? arduino : pin.label;
              const button = pin.gpio !== undefined && buttons.includes(pin.gpio);
              return <HeaderPin key={i} pin={{ ...pin, label }} side={left ? "left" : "right"}
                x={left ? (rotated ? -48 : -59) : rotated ? 20 : 8} y={12 * (rotated ? i >> 1 : i)} width={rotated ? 40 : 51} height={11.3}
                fontSize={12} gpio={gpio} input={button ? undefined : input}
                tooltip={`${name} pin ${pin.pin} · ${pin.label}${button ? " · Use Button " + (buttons.indexOf(pin.gpio!) + 1) : ""}`} />;
            })}
          </g>;
        })}
      </g>}
    </svg>}
  </NucleoFrame>;
}
