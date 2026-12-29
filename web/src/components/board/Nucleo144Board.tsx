import { useState } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import { HeaderPin, LedStatus, NucleoButton } from "./BoardParts";
import { Nucleo144Art } from "./Nucleo144Art";
import { Header, Silk } from "./nucleoArt";
import { connectors, MB1364, NUCLEO144 } from "./nucleo144";
import type { BoardInputProps } from "./pinInput";

interface Props {
  id?: keyof typeof MB1364;
  ledMask?: number;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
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

type HeaderPlace = readonly [name: keyof typeof connectors, x: number, y: number];

function PinNames({ place: [name, x, y], gpio, input }: { place: HeaderPlace } & Pick<Props, "gpio" | "input">) {
  const start = x < 35 ? 4 : 375;
  const top = TOP + y * SCALE;
  return (
    <g>
      {connectors[name].map(({ pin, gpio: index, pad, label }, i) => {
        const disabled = index === NUCLEO144.buttonGpio ? "PC13 · Use B1 (user button)"
          : pad && index === undefined ? `${pad} · Only PA–PD can be driven` : undefined;
        const text = pad && pad !== label ? `${label}/${pad}` : label;
        const color = disabled ? "debug" : pad ? "gpio" : label.endsWith("GND") ? "gnd" : "sys";
        return (
          <HeaderPin key={pin} input={input} gpio={gpio}
            pin={{ pin, gpio: disabled ? undefined : index, label: text, color }}
            x={start + (i % 2) * 92} y={top + Math.floor(i / 2) * PITCH} width={89} height={18.4} fontSize={17}
            tooltip={`${name} pin ${pin} · ${disabled ?? text}`} />
        );
      })}
      <text x={start + 90} y={top - 13} fontSize="15" fontWeight="bold" fill="#1d3f86" textAnchor="middle" fontFamily="monospace">{name}</text>
    </g>
  );
}

export function Nucleo144Board({ id = "nucleo-h743zi2", ledMask = 0, gpio, input }: Props) {
  const board = MB1364[id];
  const [morpho, setMorpho] = useState(false);
  const [zoom, setZoom] = useState(false);
  const [labels, setLabels] = useState(true);
  const on = (i: number) => Boolean(ledMask & (1 << i));
  return (
    <div className="pico-board-container" data-board-art={id}>
      <div className={zoom ? "pico-board-svg-wrapper nucleo-zoom" : "pico-board-svg-wrapper"} data-pinout={labels || undefined}>
        <div className="pico-board-svg">
          <svg viewBox="0 0 560 1098" className="nucleo-144" role="img" aria-label={`${board.boardName} board`}>
            <g transform={`translate(${LEFT} ${TOP}) scale(${SCALE})`}>
              <Nucleo144Art {...board} on={on} />
              {morphoHeaders.map(([name, x, y]) => <Header key={name} x={x} y={y} cols={2} rows={connectors[name].length / 2} kind="pads" />)}
              {zioHeaders.map(([name, x, y]) => <Header key={name} x={x} y={y} cols={2} rows={connectors[name].length / 2} kind="female" />)}
              {morphoHeaders.map(([name, x, y]) => <Silk className="pin-silk" key={name} x={x + 1.27} y={y - 1.7}>{name}</Silk>)}
              {zioHeaders.map(([name, x, y]) => <Silk className="pin-silk" key={name} x={x < 35 ? x + 6 : x - 3.4} y={y + 0.5}>{name}</Silk>)}
            </g>
            {labels && (
              <g className="pico-board-labels">
                {(morpho ? morphoHeaders : zioHeaders).map((place) =>
                  <PinNames key={place[0]} place={place} input={input} gpio={gpio} />)}
              </g>
            )}
          </svg>
        </div>
      </div>
      <div className="pico-board-footer">
        <div className="board-badge">{board.boardName}</div>
        <div className="pico-board-footer-actions">
          {board.leds.map(({ label, color }, i) => <LedStatus key={label} label={label} on={on(i)} color={light[color]} />)}
        </div>
        <div className="pico-board-footer-actions">
          <NucleoButton input={input} />
          {input?.caps?.reset && <button type="button" className="btn board-reset" disabled={!input.enabled} onClick={input.onReset}>RESET</button>}
          <button type="button" className="btn pico-label-toggle" onClick={() => { setMorpho(!morpho); setLabels(true); }}>
            Show {morpho ? "Zio" : "morpho"}
          </button>
          <button type="button" className="btn pico-label-toggle" onClick={() => setZoom(!zoom)}>
            {zoom ? "Zoom out" : "Zoom in"}
          </button>
          <button type="button" className="btn pico-label-toggle" onClick={() => setLabels(!labels)}>
            {labels ? "Hide" : "Show"} Pinout
          </button>
        </div>
      </div>
    </div>
  );
}
