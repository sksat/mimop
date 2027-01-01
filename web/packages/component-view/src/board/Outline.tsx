import { WireEnd } from "./BoardParts";
import { parseBoardView, type BoardView } from "./view";
import type { JackProps } from "./Nucleo144Art";
import { useContext } from "react";
import { ComponentPins } from "./ComponentPins";
import { BoardButton } from "./BoardButton";
import { pinButtonProps, type BoardInput } from "./pinInput";
import { readPinState } from "./pinState";
import type { BoardState } from "./Board";

export interface InventoryPin {
  name: string;
  gpio: number;
  port: string;
  aliases: string[];
  kind: "gpio";
}
export function outline(name: string, pins: InventoryPin[], count: number, buttons: string[]): BoardView {
  const rows = new Map<string, number>();
  const placed = pins.map((pin) => {
    const row = rows.get(pin.port) ?? 0;
    rows.set(pin.port, row + 1);
    const column = [...rows.keys()].indexOf(pin.port);
    return {
      name: pin.name,
      kind: pin.kind,
      gpio: pin.gpio,
      side: "left" as const,
      number: String(row + 1),
      at: { x: 4 + column * 19, y: 19 + row * 5 },
    };
  });
  return {
    version: 1,
    connectors: [],
    uarts: [],
    name,
    size: {
      width: Math.max(38, rows.size * 19, buttons.length * 12 + count * 5 + 4),
      height: 22 + Math.max(0, ...rows.values()) * 5,
    },
    pins: placed,
    background: { kind: "outline", color: "#176b50" },
    leds: Array.from({ length: count }, (_, index) => ({
      index,
      shape: "circle",
      color: "#ff4545",
      at: { x: 4 + index * 5, y: 10 },
    })),
    buttons: buttons.map((name, i) => ({
      name,
      at: { x: 4 + count * 5 + i * 12, y: 7 },
      size: { width: 10, height: 6 },
    })),
  };
}

export function Outline({
  view,
  state,
  input,
  jack,
}: {
  view: BoardView;
  jack?: JackProps;
  state?: BoardState;
  input?: BoardInput;
}) {
  parseBoardView(view);
  const marks = useContext(ComponentPins);
  const { width, height } = view.size;
  const rgb = state?.ledRgb;
  const mask = state?.ledMask ?? (rgb ? +rgb.r + 2 * +rgb.g + 4 * +rgb.b : Number(state?.ledOn));
  return (
    <div className="pico-board-svg-wrapper pico-board-svg" style={{ position: "relative" }}>
      {view.background.kind === "image" && (
        <img
          alt=""
          src={view.background.data}
          style={{ position: "absolute", inset: 0, width: "100%", height: "100%", objectFit: "contain" }}
        />
      )}
      <svg
        style={{ position: "relative", display: "block" }}
        viewBox={`0 0 ${width} ${height}`}
        role="group"
        aria-label={view.name}
        width="100%"
        fontSize={2.7}
        fill="white"
      >
        {view.background.kind === "outline" && (
          <rect width={width} height={height} rx={2} fill={view.background.color} />
        )}
        <text x={width / 2} y={4} textAnchor="middle">
          {view.name}
        </text>
        {view.pins.map(({ name, at, gpio, side, number }, i) => {
          const { out, oe } = readPinState(state?.gpio, gpio);
          const mark = marks.get(name) ?? marks.get(name.toUpperCase());
          const right = side === "right";
          return (
            <g key={i} transform={`translate(${at.x} ${at.y})`} {...pinButtonProps(input, gpio, name)}>
              <title>{[number, name, mark?.signal].filter(Boolean).join(" ")}</title>
              {mark && <WireEnd pin={mark.pin} x={at.x} y={at.y} side={side} />}
              <circle
                data-linked={mark?.linked}
                r={1.7}
                stroke={mark ? (mark.linked ? "#00e69a" : "#ef7622") : "#eac073"}
                strokeWidth={0.5}
                fill={oe ? (out ? "#ff5656" : "#469aff") : "#152528"}
              />
              <text data-pin-name fontSize={2.7} x={right ? -3 : 3} y={1} textAnchor={right ? "end" : "start"}>
                {name}
              </text>
            </g>
          );
        })}
        {view.leds.map(({ index, color, at, shape }) => (
          <rect
            key={index}
            data-led={index}
            data-on={!!(mask & (1 << index))}
            x={at.x - 1.7}
            y={at.y - 1.7}
            width={3.4}
            height={3.4}
            rx={shape === "circle" ? 1.7 : 0}
            fill={mask & (1 << index) ? color : "#373737"}
            stroke={color}
            strokeWidth={0.3}
          />
        ))}
        {view.connectors.map(({ kind, at, size }) => {
          const usb = kind === "usb";
          const enabled = usb ? input?.enabled && input.onUsbCable : jack;
          const activate = (anchor: SVGGElement) => {
            if (!enabled) return;
            if (usb) input?.onUsbCable?.(!input.usbCable);
            else jack?.open(anchor);
          };
          return (
            <g
              key={kind}
              role={enabled ? "button" : undefined}
              tabIndex={enabled ? 0 : undefined}
              aria-label={usb ? "USB cable" : "Ethernet"}
              aria-pressed={usb ? input?.usbCable : undefined}
              onClick={(e) => activate(e.currentTarget)}
              onKeyDown={(e) => {
                if (!e.repeat && (e.key === "Enter" || e.key === " ")) {
                  e.preventDefault();
                  activate(e.currentTarget);
                }
              }}
            >
              <rect
                x={at.x}
                y={at.y}
                width={size.width}
                height={size.height}
                fill={(usb ? input?.usbCable : jack?.plugged) ? "#367cd2" : "#535962"}
              />
              <text x={at.x + size.width / 2} y={at.y + size.height / 2 + 1} textAnchor="middle">
                {kind.toUpperCase()}
              </text>
            </g>
          );
        })}
        {view.buttons.map(({ name, at, size }) => (
          <BoardButton key={name} input={input} action={name} box={[at.x, at.y, size.width, size.height]}>
            <rect x={at.x} y={at.y} width={size.width} height={size.height} rx={1} fill="#28313b" />
            <text x={at.x + size.width / 2} y={at.y + size.height / 2 + 1} textAnchor="middle">
              {name}
            </text>
          </BoardButton>
        ))}
      </svg>
    </div>
  );
}
