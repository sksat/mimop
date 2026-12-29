import { useState } from "react";
import type { GpioSnapshot } from "../../worker/protocol";
import { HeaderPin, LedStatus, NucleoButton } from "./BoardParts";
import { connectors, MB1364, NUCLEO144 } from "./nucleo144";
import type { BoardInputProps } from "./pinInput";

interface Props {
  id?: keyof typeof MB1364;
  ledMask?: number;
  gpio?: GpioSnapshot;
  input?: BoardInputProps;
}

const light = { green: "#74ef73", yellow: "#ffdd44", red: "#ff605b" };
const morphoHeaders = [
  ["CN11", 25, 161], ["CN12", 515, 161],
] as const;
const zioHeaders = [
  ["CN8", 79, 294], ["CN9", 79, 456],
  ["CN7", 461, 258], ["CN10", 461, 456],
] as const;

function Connector({ name, x, y, show, gpio, input }: Props & {
  name: keyof typeof connectors; x: number; y: number; show: boolean;
}) {
  const pins = connectors[name];
  const start = x < 280 ? 4 : 375;
  return (
    <g>
      {!show && <rect x={x - 9} y={y - 9} width="38" height={pins.length * 9} rx="3" fill="#232b32" />}
      {pins.map(({ pin, gpio: index, pad, label }, i) => {
        const row = y + Math.floor(i / 2) * 18;
        const col = i % 2;
        if (!show) return <circle key={pin} cx={x + col * 20} cy={row} r="5" fill="#121619" stroke="#ccae72" strokeWidth="2" />;
        const disabled = index === NUCLEO144.buttonGpio ? "PC13 · Use B1 (user button)"
          : pad && index === undefined ? `${pad} · Only PA–PD can be driven` : undefined;
        const text = pad && pad !== label ? `${label}/${pad}` : label;
        const color = disabled ? "debug" : pad ? "gpio" : label.endsWith("GND") ? "gnd" : "sys";
        return (
          <HeaderPin key={pin} input={input} gpio={gpio}
            pin={{ pin, gpio: disabled ? undefined : index, label: text, color }}
            x={start + col * 92} y={row} width={89} height={17} fontSize={15}
            tooltip={`${name} pin ${pin} · ${disabled ?? text}`} />
        );
      })}
      <text x={show ? start + 90 : x + 10} y={y - 13} fontSize="13" fontWeight="bold">{name}</text>
    </g>
  );
}

export function Nucleo144Board({ id = "nucleo-h743zi2", ledMask = 0, gpio, input }: Props) {
  const board = MB1364[id];
  const [morpho, setMorpho] = useState(false);
  const [zoom, setZoom] = useState(false);
  const [labels, setLabels] = useState(true);
  const on = (i: number) => Boolean(ledMask & (1 << i));
  const { vcp } = board;
  const [background, foreground] = morpho ? [zioHeaders, morphoHeaders] : [morphoHeaders, zioHeaders];
  return (
    <div className="pico-board-container" data-board-art={id}>
      <div className={zoom ? "pico-board-svg-wrapper nucleo-zoom" : "pico-board-svg-wrapper"}>
        <div className="pico-board-svg">
          <svg viewBox="0 0 560 860" textAnchor="middle" fontFamily="monospace" fill="#283440" aria-label={board.boardName}>
            <rect x="8" y="10" width="544" height="842" rx="19" fill="#e3edeb" stroke="#98abae" strokeWidth="3" />
            {[30, 530].flatMap(x => [33, 830].map(y =>
              <circle key={x + "-" + y} cx={x} cy={y} r="10" fill="#25303a" stroke="#c6ac6b" strokeWidth="5" />))}
            <rect x="242" width="76" height="42" rx="5" fill="#98a5ad" stroke="#535d68" strokeWidth="3" />
            <rect x="254" width="52" height="10" fill="#252d39" />
            <text x="280" y="67" fontSize="18" fontWeight="bold">ST-LINK USB</text>
            <text x="280" y="91" fontSize="15">VCP · {vcp.peripheral} · {vcp.tx}/{vcp.rx}</text>
            <rect x="84" y="36" width="64" height="64" fill="#303943" rx="3" />
            <text x="116" y="74" fill="white">V3E</text>
            {Array.from({ length: 6 }, (_, i) => <rect key={i} x={391 + i * 18} y="56" width="13" height="24" fill="#bda575" />)}
            <path d="M12 120H548" stroke="#708388" strokeDasharray="6 5" strokeWidth="3" />
            <text x="280" y="151" fontSize="21" fontWeight="bold">{id.toUpperCase()}</text>
            <text x="280" y="179" fontSize="14">MB1364 · Nucleo-144</text>
            <circle cx="231" cy="230" r="24" fill="#2776c6" stroke="#414b56" strokeWidth="7" />
            <circle cx="329" cy="230" r="24" fill="#262f36" stroke="#869497" strokeWidth="7" />
            <text x="231" y="279">B1 PC13</text><text x="329" y="279">RESET</text>
            {board.leds.map(({ label, pad, color }, i) => (
              <g key={label} transform={`translate(${220 + i * 60} 326)`} data-led={label} data-on={on(i)}>
                <rect x="-14" y="-11" width="28" height="22" rx="4" stroke="#465560" strokeWidth="3"
                  fill={on(i) ? light[color] : "#34424b"} style={{ filter: on(i) ? `drop-shadow(0 0 7px ${color})` : undefined }} />
                <text y="34" fontWeight="bold">{label}</text><text y="51" fontSize="14">{pad}</text>
              </g>
            ))}
            <g transform="translate(280 497)">
              {[0, 90, 180, 270].map(angle =>
                <path key={angle} transform={`rotate(${angle})`} d="M-72 -78H72" stroke="#73838d" strokeWidth="16" strokeDasharray="2 2" />)}
              <rect x="-74" y="-74" width="148" height="148" rx="5" fill="#222c36" />
              <circle cx="-59" cy="-59" r="5" fill="#56616b" />
              <text y="-7" fill="white" fontSize="17">{board.mcuName}</text>
              <text y="21" fill="#afc4d3">{board.coreName}</text>
            </g>
            <rect x="231" y="626" width="98" height="38" rx="15" fill="#a2afb9" stroke="#64737e" strokeWidth="3" />
            <text x="280" y="651">32.768 kHz</text>
            <g className="pico-board-labels">
              {background.map(([name, x, y]) =>
                <Connector key={name} name={name} x={x} y={y} show={false} />)}
              {foreground.map(([name, x, y]) =>
                <Connector key={name} name={name} x={x} y={y} show={labels} input={input} gpio={gpio} />)}
            </g>
            <rect x="111" y="798" width="87" height="59" rx="4" fill="#a5b1b7" stroke="#566874" strokeWidth="3" />
            <text x="155" y="832">USB OTG</text>
            <rect x="335" y="782" width="133" height="76" rx="4" fill="#a5b1b7" stroke="#566874" strokeWidth="3" />
            <text x="401" y="812">ETHERNET</text>
            <rect x="354" y="824" width="94" height="28" fill="#29323a" />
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
