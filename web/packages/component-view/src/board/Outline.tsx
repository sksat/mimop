import { WireEnd } from "./BoardParts";
import { parseBoardView, type BoardView } from "./view";
import type { JackProps } from "./Nucleo144Art";
import { useContext } from "react";
import { rail } from "./headerSignal";
import { ComponentPins } from "./ComponentPins";
import { BoardButton } from "./BoardButton";
import { pinButtonProps, type BoardInput } from "./pinInput";
import { readPinState } from "./pinState";
import type { BoardState } from "./Board";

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
          const target = mark?.pin ?? rail(name);
          const right = side === "right";
          return (
            <g key={i} transform={`translate(${at.x} ${at.y})`} {...pinButtonProps(input, gpio, name)}>
              <title>{[number, name, mark?.signal].filter(Boolean).join(" ")}</title>
              {target && <WireEnd pin={target} x={0} y={0} side={side} />}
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
        {view.leds.map(({ index, name, color, at, shape }) => (
          <rect
            key={index}
            data-led={index}
            data-on={!!(mask & (1 << index))}
            role="img"
            aria-label={`${name ?? `LED ${index + 1}`} ${mask & (1 << index) ? "on" : "off"}`}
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
