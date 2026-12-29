import { useState, type ReactNode } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import { HeaderPin, NucleoButton } from "./BoardParts";
import { padName } from "./nucleoHeaders";
import type { PinColor } from "./pinColors";
import type { BoardInputProps } from "./pinInput";

function defaultColor(label: string): PinColor {
  if (/^[AD]?GND$/.test(label)) return "gnd";
  if (label === "NC") return "debug";
  if (label === "NRST" || label === "BOOT0") return "sys";
  return "pwr";
}

interface PinNamesProps {
  name: string;
  pins: readonly { pin: number; label: string; pad?: string; gpio?: number; color?: PinColor }[];
  buttonGpio: number;
  /** Left edge of the names in each column. */
  columns: readonly number[];
  /** Height of the first pin's centre, in the units of the drawing. */
  top: number;
  pitch: number;
  width: number;
  height: number;
  fontSize: number;
  /** Middle and baseline of the connector's own name. */
  caption: readonly [x: number, y: number];
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

/** The names of one header, each on the row of its pin. */
export function NucleoPinNames({ name, pins, buttonGpio, columns, top, pitch, width, height, fontSize, caption, gpio, input }: PinNamesProps) {
  return (
    <g data-connector={name}>
      {pins.map(({ pin, label, gpio: index, pad = index === undefined ? undefined : padName(index), color }, i) => {
        const disabled = index === buttonGpio ? "PC13 · Use B1 (user button)"
          : pad && index === undefined ? `${pad} · Only PA–PD can be driven` : undefined;
        const text = pad && pad !== label ? `${label}/${pad}` : label;
        return (
          <HeaderPin key={pin} input={input} gpio={gpio} shortName={label}
            pin={{ pin, gpio: disabled ? undefined : index, label: text, color: disabled ? "debug" : color ?? (pad ? "gpio" : defaultColor(label)) }}
            x={columns[i % columns.length]} y={top + Math.floor(i / columns.length) * pitch} width={width} height={height} fontSize={fontSize}
            tooltip={`${name} pin ${pin} · ${disabled ?? text}`} />
        );
      })}
      <text x={caption[0]} y={caption[1]} fontSize={fontSize * 0.88} fontWeight="bold" fill="#1d3f86" textAnchor="middle" fontFamily="monospace">{name}</text>
    </g>
  );
}

interface NucleoFrameProps<View extends string> {
  id: string;
  boardName: string;
  /** The header sets, the default one first. */
  views: readonly [View, View];
  zoomable?: boolean;
  leds: ReactNode;
  input?: BoardInputProps;
  children: (view: View | undefined) => ReactNode;
}

/** The drawing of a Nucleo with the controls below it. */
export function NucleoFrame<View extends string>({ id, boardName, views, zoomable, leds, input, children }: NucleoFrameProps<View>) {
  const [second, setSecond] = useState(false);
  const [zoom, setZoom] = useState(false);
  const [names, setNames] = useState(true);
  return (
    <div className="pico-board-container" data-board-art={id}>
      <div className={zoom ? "pico-board-svg-wrapper nucleo-zoom" : "pico-board-svg-wrapper"} data-pinout={names || undefined}>
        <div className="pico-board-svg">{children(names ? views[Number(second)] : undefined)}</div>
      </div>
      <div className="pico-board-footer">
        <div className="board-badge">{boardName}</div>
        <div className="pico-board-footer-actions">{leds}</div>
        <div className="pico-board-footer-actions">
          <NucleoButton input={input} />
          {input?.caps?.reset && <button type="button" className="btn board-reset" disabled={!input.enabled} onClick={input.onReset}>RESET</button>}
          <button type="button" className="btn pico-label-toggle" onClick={() => { setSecond(!second); setNames(true); }}>
            Show {views[Number(!second)]}
          </button>
          {zoomable && <button type="button" className="btn pico-label-toggle" onClick={() => setZoom(!zoom)}>
            {zoom ? "Zoom out" : "Zoom in"}
          </button>}
          <button type="button" className="btn pico-label-toggle" onClick={() => setNames(!names)}>
            {names ? "Hide" : "Show"} Pinout
          </button>
        </div>
      </div>
    </div>
  );
}
