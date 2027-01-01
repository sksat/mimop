import { ViewOptions } from "./ViewOptions";
import { Fragment, useState, type ReactNode } from "react";
import type { GpioState } from "./pinState";
import { HeaderPin } from "./BoardParts";
import { padIndex, padName } from "./nucleoHeaders";
import type { PinColor } from "./pinColors";
import { NucleoInputs, type BoardInput } from "./pinInput";

function defaultColor(label: string): PinColor {
  if (/^[AD]?GND$/.test(label)) return "gnd";
  if (label === "NC") return "nc";
  if (label === "NRST" || label === "BOOT0") return "sys";
  return "pwr";
}

export interface NameColumn {
  /** Left edge of the names. */
  x: number;
  /** Width, when it differs from the other columns. */
  width?: number;
  /** Height of each name, when the names are not level with their pins. */
  rows?: readonly number[];
  /** Pin, bend and name end of the line that joins a pin to a name further away. */
  line?: readonly [pin: number, bend: number, name: number];
}

interface PinNamesProps {
  name: string;
  pins: readonly { pin: number; label: string; pad?: string; gpio?: number; color?: PinColor }[];
  buttonGpio: number;
  columns: readonly NameColumn[];
  /** The half of the board that the header is on. */
  half: "left" | "right";
  /** Height of the first pin's centre, in the units of the drawing. */
  top: number;
  pitch: number;
  width: number;
  height: number;
  fontSize: number;
  /** Middle and baseline of the connector's own name. */
  caption: readonly [x: number, y: number];
  gpio?: GpioState;
  input?: BoardInput;
}

/** The names of one header, each on the row of its pin. */
export function NucleoPinNames({ name, pins, buttonGpio, columns, half, top, pitch, width, height, fontSize, caption, gpio, input }: PinNamesProps) {
  /** The wires of the inner names lead to the edge of the board, between the outer names. */
  const wireOf = ({ x, width: own = width }: NameColumn, y: number, row: number) => {
    const outer = columns.length === 2 ? columns[half === "left" ? 0 : 1] : undefined;
    const end = half === "left" ? x : x + own;
    if (!outer || outer.x === x) return { side: half, x: end, y };
    const other = outer.rows?.[row] ?? top + row * pitch;
    const gap = other + (y < other ? -1 : 1) * pitch / 2;
    const edges = [outer.x, outer.x + (outer.width ?? width)];
    if (half === "left") edges.reverse();
    return { side: half, lead: [[end, y], [edges[0], gap]] as const, x: edges[1], y: gap };
  };
  return (
    <g data-connector={name}>
      {pins.map(({ pin, label, gpio: index, pad = index === undefined ? undefined : padName(index), color }, i) => {
        const { x, rows, line, width: columnWidth = width } = columns[i % columns.length];
        const row = Math.floor(i / columns.length);
        const pinY = top + row * pitch;
        const y = rows?.[row] ?? pinY;
        const disabled = index === buttonGpio ? "PC13 · Use B1 (user button)"
          : pad && index === undefined ? `${pad} · No GPIO input` : undefined;
        const measured = disabled && pad && input?.analogPins?.has(padIndex(pad));
        const text = pad && pad !== label ? `${label}/${pad}` : label;
        return <Fragment key={pin}>
          {line && <polyline points={`${line[0]},${pinY} ${line[1]},${y} ${line[2]},${y}`} fill="none" stroke="#5f86d6" strokeWidth={pitch * 0.08} />}
          <HeaderPin input={input} gpio={gpio} side={(columns.length === 2 ? i % 2 === 0 : name === "CN5" || name === "CN9") ? "left" : "right"}
            analogPin={pad ? padIndex(pad) : index}
            pin={{ pin, gpio: disabled ? undefined : index, label: text, color: measured ? "adc" : disabled ? "nc" : color ?? (pad ? "gpio" : defaultColor(label)) }}
            x={x} y={y} width={columnWidth} height={height} fontSize={fontSize}
            wire={wireOf(columns[i % columns.length], y, row)}
            tooltip={`${name} pin ${pin} · ${!measured && disabled || text}`} />
        </Fragment>;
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
  leds: ReactNode;
  input?: BoardInput;
  children: (view: View | undefined) => ReactNode;
}

/** The drawing of a Nucleo with the controls below it. */
export function NucleoFrame<View extends string>({ id, boardName, views, leds, input, children }: NucleoFrameProps<View>) {
  const [second, setSecond] = useState(false);
  const [names, setNames] = useState(true);
  return (
    <div className="pico-board-container" data-board-art={id}>
      <div className="pico-board-svg-wrapper" data-pinout={names || undefined}>
        <NucleoInputs.Provider value={input}>
          <div className="pico-board-svg">{children(names ? views[Number(second)] : undefined)}</div>
        </NucleoInputs.Provider>
      </div>
      <div className="pico-board-footer">
        <div className="board-status">
          <div className="board-badge">{boardName}</div>
          {leds}
        </div>
        <ViewOptions>
          <button type="button" className="btn pico-label-toggle" onClick={() => { setSecond(!second); setNames(true); }}>
            Show {views[Number(!second)]}
          </button>
          <button type="button" className="btn pico-label-toggle" onClick={() => setNames(!names)}>
            {names ? "Hide" : "Show"} Pinout
          </button>
        </ViewOptions>
      </div>
    </div>
  );
}
