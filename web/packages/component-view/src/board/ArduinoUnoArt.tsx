import type { CSSProperties } from "react";
import { Chips, Header, Hole, Led, Silk, Soic, type Chip } from "./nucleoArt";
import { LEFT_ROWS, RIGHT_ROWS, UNO_OVERHANG, UNO_PITCH, headerRow } from "./arduinoUnoLayout";

const LEFT_NAMES = ["", "IOREF", "RESET", "3.3V", "5V", "GND", "GND", "VIN", "A0", "A1", "A2", "A3", "A4", "A5"];
const RIGHT_NAMES = ["", "", "AREF", "GND", "13", "12", "~11", "~10", "~9", "8", "7", "~6", "~5", "4", "~3", "2", "TX→1", "RX←0"];
const HOLES = [[50.8, 15.24], [35.56, 66.04], [7.62, 66.04], [2.54, 13.97]] as const;
const OUTLINE = "M1 0H52.34Q53.34 0 53.34 1V64.516L51.816 66.04H39.116L36.576 68.58H3.81L1.27 66.04H1Q0 66.04 0 65.04V1Q0 0 1 0Z";

const PARTS: Chip[] = [
  ["c", 29.7, 12.2], ["c", 29.6, 16.1], ["c", 29.6, 19], ["c", 29.6, 22.2],
  ["c", 41.8, 12.7], ["R", 33.6, 12.7], ["c", 31.1, 27.9], ["r", 29.5, 27.9],
  ["C", 24.8, 41.2], ["C", 22.7, 41.2], ["C", 22.7, 45.6], ["C", 15.5, 18.4], ["C", 15.5, 25.5],
  ["r", 25.8, 8.3], ["R", 42.3, 27.9],
];

/** Four resistors in one package. */
function ResistorNetwork({ x, y }: { x: number; y: number }) {
  return <g><rect x={x - 1.6} y={y - 0.8} width="3.2" height="1.6" fill="#cfd4d8" /><rect x={x - 1.6} y={y - 0.45} width="3.2" height="0.9" fill="#25272b" /></g>;
}

function Capacitor({ x, y }: { x: number; y: number }) {
  return (
    <g transform={`translate(${x} ${y})`}>
      <path d="M-3.3 -3.3H2.3L3.3 -2.3V2.3L2.3 3.3H-3.3Z" fill="#1d1e21" />
      <circle r="3.05" fill="#c9cdd1" stroke="#8f959b" strokeWidth="0.2" />
      <path d="M-3.05 0A3.05 3.05 0 0 0 -1.4 2.71V-2.71A3.05 3.05 0 0 0 -3.05 0Z" fill="#2b2d31" />
      <text x="0.9" y="-0.2" fontSize="1.35" textAnchor="middle" fontFamily="sans-serif" fill="#33363a">47</text>
      <text x="0.9" y="1.3" fontSize="1.35" textAnchor="middle" fontFamily="sans-serif" fill="#33363a">25V</text>
    </g>
  );
}

/** The ATmega328P in its socket, with the notch and pin 1 at the ICSP end. */
function Dip28({ x, y }: { x: number; y: number }) {
  const pins = headerRow(-6.5 * UNO_PITCH, 14);
  return (
    <g transform={`translate(${x} ${y})`}>
      <rect x="-5.1" y="-17.9" width="10.2" height="35.8" rx="0.4" fill="#17181a" />
      {pins.flatMap((py) => [-1, 1].map((side) => (
        <path key={`${side}${py}`} d={`M${side * 4.4} ${py}H${side * 3.2}`} stroke="#c3c8cd" strokeWidth="1.15" />
      )))}
      <path d="M-3.4 -17.4H3.4V17.4H1.1A1.1 1.1 0 0 0 -1.1 17.4H-3.4Z" fill="#2b2d31" stroke="#0e0f10" strokeWidth="0.2" />
      <circle cx="2.3" cy="16.2" r="0.55" fill="#17181a" />
      <g transform="rotate(90)" fontFamily="sans-serif" fill="#c4c8cc" textAnchor="middle">
        <text y="-0.5" fontSize="2.5" fontWeight="600">ATMEGA328P-PU</text>
        <text y="2" fontSize="1.7">AVR</text>
      </g>
    </g>
  );
}

export function ArduinoUnoArt({ ledOn }: { ledOn: boolean | undefined }) {
  return (
    <g style={{ "--pcb": "#00738c", "--silk": "#f4fafb" } as CSSProperties}>
      <path d={OUTLINE} fill="var(--pcb)" stroke="#00566a" strokeWidth="0.35" />
      {HOLES.map(([x, y]) => <Hole key={`${x},${y}`} x={x} y={y} />)}

      {/* USB type B and the DC jack */}
      <g>
        <path d="M30.7 4.2H45.2" stroke="#9aa1a7" strokeWidth="1.6" />
        <rect x="31.95" y={-UNO_OVERHANG} width="12" height="16.4" rx="0.3" fill="#ccd1d5" stroke="#8b9299" strokeWidth="0.25" />
        <rect x="31.95" y={-UNO_OVERHANG} width="12" height="1" fill="#eceef0" stroke="#8b9299" strokeWidth="0.15" />
        <path d="M34.2 1.2V7M41.7 1.2V7" stroke="#9aa1a7" strokeWidth="0.7" />
      </g>
      <g fill="#202124" stroke="#0e0f10" strokeWidth="0.2">
        <rect x="2.9" y="-1.5" width="9" height="14.4" rx="0.4" />
        <rect x="2.9" y="-1.5" width="9" height="3" rx="0.4" fill="#2f3135" />
        <path d="M4.6 3.4H10.2V11.6H4.6Z" fill="#2a2c30" />
      </g>

      <Header x={2.54} y={27.94} rows={8} kind="female" />
      <Header x={2.54} y={50.8} rows={6} kind="female" />
      <Header x={50.8} y={18.796} rows={10} kind="female" />
      <Header x={50.8} y={45.72} rows={8} kind="female" />
      <Header x={44.75} y={15.8} cols={2} rows={3} />
      <Header x={25.3} y={63.5} cols={3} rows={2} />

      <g data-part="reset">
        <path d="M45.1 4.3H53.1M45.1 8.7H53.1" stroke="#b7bdc4" strokeWidth="1" />
        <rect x="46.1" y="3.4" width="6.2" height="6.2" rx="0.4" fill="#d7dadd" stroke="#8b9299" strokeWidth="0.2" />
        <circle cx="49.2" cy="6.5" r="1.8" fill="#b3372b" stroke="#7c231a" strokeWidth="0.25" />
      </g>

      {/* USB interface, crystal, fuse and supply */}
      <g>
        <rect x="32.1" y="17.5" width="5" height="5" rx="0.2" fill="#25272b" stroke="#c3c8cd" strokeWidth="0.45" strokeDasharray="0.28 0.28" />
        <rect x="32.2" y="17.6" width="4.8" height="4.8" rx="0.2" fill="#25272b" />
        <circle cx="33" cy="21.6" r="0.3" fill="#5a5e64" />
        <rect x="23.8" y="13.3" width="4.9" height="11.4" rx="2.4" fill="#c4cace" stroke="#858c93" strokeWidth="0.25" />
        <rect x="24.5" y="14" width="3.5" height="10" rx="1.75" fill="#d9dde0" />
        <text transform="translate(25.7 19) rotate(90)" fontSize="1.5" textAnchor="middle" fontFamily="sans-serif" fill="#5c636a">16.000</text>
        <rect x="24.1" y="2.4" width="4.8" height="3.4" rx="0.2" fill="#c9a544" stroke="#c3c8cd" strokeWidth="0.3" />
        <text transform="translate(26 4.1) rotate(90)" fontSize="1.2" textAnchor="middle" fontFamily="sans-serif" fill="#4b3a0c">501V</text>
        <g>
          <path d="M14 11.2H20.8" stroke="#c3c8cd" strokeWidth="0.8" strokeDasharray="0.9 1.4" strokeDashoffset="-0.7" />
          <rect x="14" y="4.3" width="6.8" height="1.6" fill="#c3c8cd" transform="translate(1.7 0) scale(0.75 1)" />
          <rect x="14" y="6" width="6.8" height="4.4" rx="0.2" fill="#232529" />
        </g>
        <Soic x={20.4} y={19} w={3} h={3} leads={4} rotate={90} />
        <Soic x={15.4} y={21.9} w={1.6} h={2.6} leads={3} />
        <Capacitor x={9.3} y={18.5} />
        <Capacitor x={9.3} y={25.6} />
        <rect x="1.1" y="18.6" width="3.4" height="5.8" fill="#c3c8cd" transform="translate(0 0.1)" />
        <rect x="1" y="19.4" width="3.6" height="4.3" rx="0.2" fill="#232529" />
        <path d="M1 20.3H4.6" stroke="#9aa0a6" strokeWidth="0.35" />
      </g>
      <ResistorNetwork x={36.8} y={12.8} />
      <ResistorNetwork x={39.8} y={27.9} />
      <ResistorNetwork x={23.9} y={27.9} />
            <Chips parts={PARTS} />
      <Dip28 x={16.45} y={46.1} />

      <g data-part="leds">
        {([["L", 44.2, ledOn === true, "#ffc53d"], ["TX", 36.9, false, ""], ["RX", 33.6, false, ""]] as const).map(([name, x, on, color]) => (
          <g key={name}>
            <g transform={`rotate(90 ${x} 27.9)`}><Led x={x} y={27.9} on={on} color={color} label={name} /></g>
            <Silk x={x} y={25.9} size={1.6} bold>{name}</Silk>
          </g>
        ))}
        <Led x={27.85} y={59.3} on={false} color="" label="ON" />
        <Silk x={27.85} y={57.4} size={1.6} bold>ON</Silk>
      </g>

      {/* Printing. The large words are turned with the board. */}
      {LEFT_ROWS.map((y, i) => <Silk key={y} x={4.6} y={y + 0.55} size={1.5} anchor="start" bold>{LEFT_NAMES[i]}</Silk>)}
      {RIGHT_ROWS.map((y, i) => <Silk key={y} x={48.7} y={y + 0.55} size={1.5} anchor="end" bold>{RIGHT_NAMES[i]}</Silk>)}
      <path d="M43.6 29.4V64.3" stroke="var(--silk)" strokeWidth="0.25" />
      <Silk x={42} y={56.5} size={1.7} rotate={90} bold>DIGITAL (PWM~)</Silk>
      <Silk x={9.6} y={42} size={1.6} rotate={90} bold>POWER</Silk>
      <Silk x={9.6} y={57.2} size={1.6} rotate={90} bold>ANALOG IN</Silk>
      <Silk x={34.2} y={39.6} size={4.1} rotate={90} bold>ARDUINO</Silk>
      <rect x="33.3" y="49.2" width="5" height="11.4" rx="2.5" fill="none" stroke="var(--silk)" strokeWidth="0.4" transform="translate(0 0.6)" />
      <Silk x={34.5} y={55.5} size={3.6} rotate={90} bold>UNO</Silk>
      <Silk x={45.2} y={12.6} size={1.4}>ICSP2</Silk>
      <Silk x={22.2} y={65.3} size={1.4} rotate={90}>ICSP</Silk>
      <Silk x={49.2} y={2.4} size={1.4}>RESET</Silk>
    </g>
  );
}
