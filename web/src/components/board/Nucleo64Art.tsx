import type { CSSProperties, ReactNode } from "react";
import { Chips, EsdMark, Header, Hole, Jumper, Led, NucleoMark, Qfp, Silk, Soic, TactButton, Usb, type Chip } from "./nucleoArt";
import type { Nucleo64Profile } from "./nucleo64";
import { NUCLEO64_HEADERS, NUCLEO64_PLACE, NUCLEO64_VIEW } from "./nucleo64Layout";

const PLACE = `translate(${NUCLEO64_PLACE.x} ${NUCLEO64_PLACE.y}) scale(${NUCLEO64_PLACE.scale})`;

const OUTLINE = "M2 0H68A2 2 0 0 1 70 2V78.4A2 2 0 0 1 68 80.4H48.6L46.5 82.5H13.5L11.4 80.4H2A2 2 0 0 1 0 78.4V2A2 2 0 0 1 2 0Z";

const RIGHT_NAMES = ["SCL/D15", "SDA/D14", "AVDD", "GND", "SCK/D13", "MISO/D12", "MOSI/D11", "CS/D10", "PWM/D9", "D8",
  "D7", "PWM/D6", "PWM/D5", "D4", "PWM/D3", "D2", "TX/D1", "RX/D0"];
const LEFT_NAMES = ["", "IOREF", "NRST", "3V3", "5V", "GND", "GND", "VIN", "A0", "A1", "A2", "A3", "A4", "A5"];

/** What both board revisions have in the same place (UM1724 Figure 5, UM2324 Figure 5). */
function Common({ cuts, children }: { cuts: readonly (readonly [number, number])[]; children: ReactNode }) {
  return (
    <>
      <path d={OUTLINE} fill="var(--pcb)" stroke="#aab6c4" strokeWidth="0.3" />
      {cuts.map(([from, to]) =>
        <rect key={from} x={from} y="24.5" width={to - from} height="1" rx={from === 0 || to === 70 ? 0 : 0.5} fill="#222228" />)}
      <Hole x={10.87} y={27.9} /><Hole x={59.13} y={29.2} /><Hole x={43.9} y={79.9} />
      {Object.entries(NUCLEO64_HEADERS).map(([name, place]) => <Header key={name} {...place} kind={place.cols === 1 ? "female" : "male"} />)}
      {LEFT_NAMES.map((name, i) => <Silk className="pin-silk" key={i} x={12.6} y={42.4 + i * 2.54 + (i > 7 ? 2.54 : 0)} anchor="start">{name}</Silk>)}
      {RIGHT_NAMES.map((name, i) => <Silk className="pin-silk" key={i} x={57.4} y={33.3 + i * 2.54 + (i > 9 ? 1.48 : 0)} anchor="end">{name}</Silk>)}
      <Silk className="pin-silk" x={4.5} y={79.8}>CN7</Silk><Silk className="pin-silk" x={65.5} y={79.8}>CN10</Silk>
      {children}
    </>
  );
}

function Mcu({ x, y, name, core }: { x: number; y: number; name: string; core: string }) {
  return (
    <>
      {[45, 135, 225, 315].map((angle) =>
        <rect key={angle} x="-1.1" y="-8.7" width="2.2" height="0.9" fill="#c4c9ce" transform={`translate(${x} ${y}) rotate(${angle})`} />)}
      <Qfp x={x} y={y} size={10} leads={16}>
        <g fill="#dfe3e6" textAnchor="middle" fontFamily="sans-serif">
          <text y="-0.4" fontSize="1.25" fontWeight="600">{name}</text>
          <text y="1.6" fontSize="1.2">{core}</text>
        </g>
      </Qfp>
    </>
  );
}

const MB1136_CHIPS: Chip[] = [
  ["R", 13.2, 7], ["R", 13.2, 10.9], ["R", 13.2, 12.8], ["R", 13.2, 14.8], ["R", 13.2, 16.7], ["R", 18.7, 13.5], ["R", 18.7, 15.4], ["C", 18.7, 17.3], ["R", 18.7, 19.2],
  ["c", 22.6, 15], ["c", 22.6, 18.4], ["c", 28.4, 7], ["r", 29.6, 7], ["c", 32.8, 6.9], ["r", 35, 6.9], ["r", 36.2, 6.9], ["c", 28.9, 16.5], ["C", 37.8, 21.7],
  ["c", 42.3, 12.3], ["r", 44.2, 12.3], ["r", 45.7, 12.3], ["r", 47.6, 12.3], ["R", 44, 17], ["R", 44, 19], ["c", 47, 17.4], ["c", 48.8, 17.4], ["c", 50.8, 20.6], ["c", 52.6, 20.6],
  ["r", 54.4, 12.3], ["r", 55.8, 12.3], ["r", 57.2, 12.3], ["r", 58.6, 12.3], ["r", 60, 12.3], ["C", 35, 26.7], ["R", 35, 28.6], ["C", 35, 30.6], ["R", 35, 32.4],
  ["c", 40.4, 39.7], ["c", 41.9, 39.7], ["c", 49, 39.7], ["c", 50.4, 39.7], ["r", 47.6, 43.1], ["r", 22.9, 47.4], ["c", 28.7, 45.6], ["c", 26.6, 47.6], ["C", 43.3, 52], ["C", 42.8, 54], ["C", 45.8, 54], ["C", 42.8, 56.3], ["C", 45.8, 56.3],
  ["r", 21.7, 61.5], ["c", 23.6, 61.5], ["C", 43.8, 62.6], ["C", 24.3, 69], ["C", 35.4, 67.8], ["C", 24.3, 77], ["c", 29, 76.2], ["c", 31, 76.2],
];

function Mb1136({ profile, on }: { profile: Nucleo64Profile; on: boolean }) {
  return (
    <Common cuts={[[0, 15.9], [18.4, 38.3], [41.8, 50.3], [53.4, 70]]}>
      <Usb x={47} top={-1.4} w={7.7} h={9.4} />
      <Header x={3.26} y={3.9} rows={2} /><Header x={66.7} y={3.9} rows={2} />
      <Header x={8.3} y={9} rows={6} /><Header x={12.1} y={19.5} rows={2} />
      <Header x={3.26} y={18.9} rows={2} kind="pads" />
      <Header x={33} y={2.6} cols={2} rows={1} />
      <Jumper x={22.3} y={2.6} vertical /><Jumper x={22.3} y={7.7} vertical />
      <Silk x={19.9} y={6.4} rotate={-90}>ST-LINK</Silk><Silk x={26} y={6.4} rotate={-90}>NUCLEO</Silk>
      <Silk x={8.3} y={7.2}>SWD</Silk><Silk x={14.3} y={20.1} anchor="start">TX</Silk><Silk x={14.3} y={22.7} anchor="start">RX</Silk>
      <NucleoMark x={3.6} y={11.4} /><Silk x={3.7} y={15.4}>Nucleo</Silk>
      <rect x={23.5} y={10.8} width={3.8} height={10.4} rx={1.9} fill="#dfe3e6" stroke="#9aa2aa" strokeWidth="0.3" />
      <Qfp x={34.9} y={15.4} size={7} leads={12} />
      <Silk x={40.6} y={5.6} rotate={-90}>USB PWR</Silk>
      <rect x={58.6} y={5.2} width={3.2} height={3.6} rx="0.3" fill="#f7f7f2" stroke="#a3a99f" strokeWidth="0.2" /><circle cx={60.2} cy={7} r={1} fill="#dfe2d6" />
      <Silk x={60.2} y={4.5}>LD1</Silk><Silk x={60} y={10.7}>COM</Silk>
      <EsdMark x={65.8} y={11.6} />
      <Soic x={51.2} y={16.9} w={2.4} h={2.2} leads={3} /><Soic x={55.6} y={16.4} w={2} h={2.4} leads={2} /><Soic x={61.2} y={19.6} w={4.2} h={5} leads={4} />
      <Chips parts={MB1136_CHIPS} />
      <TactButton action="B1" x={26.6} y={29.6} cap="#1f49d8" /><TactButton action="RESET" x={43.2} y={29.6} cap="#17181a" />
      <Silk x={17.5} y={27.9} size={1.9} bold>USER</Silk><Silk className="pin-silk" x={18.2} y={31.4}>B1</Silk>
      <Silk x={51.3} y={27.9} size={1.9} bold>RESET</Silk><Silk className="pin-silk" x={50.6} y={31.4}>B2</Silk>
      <rect x={17.8} y={33.6} width={5.4} height={2.9} fill="#2a2c30" />
      <rect x={18.8} y={37.4} width={4.6} height={3.2} fill="#e5ae33" stroke="#a87a1d" strokeWidth="0.2" />
      <Soic x={28.6} y={36.6} w={3.4} h={6.2} leads={3} /><rect x={30.6} y={35} width={1.9} height={3.2} fill="#c4c9ce" />
      <rect x={34.2} y={34.9} width={1.8} height={4.2} fill="#d9a236" />
      <Header x={43.2} y={34.9} cols={3} rows={1} /><Jumper x={45.74} y={34.9} />
      <Silk className="pin-silk" x={39.8} y={35.5}>E5V</Silk>
      <Header x={33.1} y={41.2} cols={2} rows={1} /><Jumper x={33.1} y={41.2} /><Silk x={34.4} y={44.3}>IDD</Silk>
      <rect x={44.3} y={37.8} width={3} height={3.4} fill="#2a2c30" />
      <Led x={44.4} y={43.4} on={on} color="#4dff5b" className="nucleo-ld2" /><Silk x={44.4} y={47} size={1.9} bold>{profile.ledLabel}</Silk>
      <Led x={22.8} y={44.2} on={false} color="#ff605b" /><Silk className="pin-silk" x={19.9} y={44.8}>LD3</Silk>
      <Mcu x={32.35} y={58.5} name={profile.mcuName} core={profile.coreName} />
      <rect x={16.9} y={71.5} width={7} height={4.2} rx="0.3" fill="#33363b" stroke="#aab0b6" strokeWidth="0.3" />
      <rect x={25.4} y={71} width={10.6} height={4.4} rx={2.2} fill="none" stroke="var(--silk)" strokeWidth="0.25" />
      <circle cx={28.3} cy={73.2} r={0.7} fill="#f8f5ea" stroke="#c9a04a" strokeWidth="0.35" /><circle cx={33.1} cy={73.2} r={0.7} fill="#f8f5ea" stroke="#c9a04a" strokeWidth="0.35" />
      <Silk x={41.6} y={71} size={2.1} bold>STM32</Silk><Silk x={41.6} y={73.6} size={2.1} bold>Nucleo</Silk>
      <Silk className="pin-silk" x={13.3} y={33.5} anchor="start">MB1136</Silk>
      <Silk x={28.6} y={80.9} size={2.5} bold>{profile.silkscreen}</Silk>
    </Common>
  );
}

const MB1360_CHIPS: Chip[] = [
  ["R", 12.2, 3.8], ["R", 12.2, 5.4], ["R", 12.2, 11.3], ["R", 12.2, 12.9], ["R", 12.2, 14.4], ["R", 12.2, 15.9], ["C", 23.6, 14], ["C", 23.6, 16], ["C", 27.8, 18.7],
  ["r", 29.2, 8.6], ["r", 30.7, 8.6], ["c", 32.2, 8.6], ["r", 34, 8.6], ["r", 36.9, 8.6], ["r", 38.4, 8.6], ["r", 43.2, 8.6], ["r", 44.8, 8.6], ["C", 42, 12], ["C", 42, 16.4], ["C", 42, 18.2],
  ["r", 30.6, 22.6], ["r", 32.2, 22.6], ["c", 37.9, 22.6], ["r", 39.4, 22.6], ["c", 52.4, 8.7], ["r", 54, 8.7], ["r", 55.4, 8.7], ["r", 57, 8.7], ["r", 60, 8.7], ["r", 61.5, 8.7], ["c", 55.8, 17], ["c", 57.4, 17], ["c", 61, 17],
  ["c", 50.8, 21], ["c", 52.3, 21], ["c", 53.8, 21], ["r", 64.7, 13.2], ["r", 67.8, 13.2], ["r", 67.2, 17.2], ["c", 63, 21], ["r", 19.6, 27.6], ["r", 18, 31], ["c", 19.6, 31], ["c", 16.1, 36.8], ["c", 28.6, 41.4], ["r", 10.8, 36.9],
  ["r", 39, 42.9], ["c", 40.4, 42.9], ["c", 41.9, 42.9], ["c", 47.8, 42.9], ["c", 49.3, 42.9], ["C", 19.4, 54.4], ["C", 19.4, 57], ["C", 18.6, 60], ["C", 18.6, 62.4], ["R", 25.4, 53.6], ["R", 25.4, 55.4], ["R", 25.4, 61], ["R", 25.4, 62.8],
];

function Mb1360({ profile, on }: { profile: Nucleo64Profile; on: boolean }) {
  return (
    <Common cuts={[[0, 16], [18.4, 38.6], [42, 50.5], [53.6, 70]]}>
      <Usb x={47.2} top={-1.2} w={7.6} h={5.7} />
      <Header x={3.26} y={3.8} rows={2} /><Jumper x={3.26} y={3.8} vertical /><Header x={66.6} y={3.8} rows={2} /><Jumper x={66.6} y={3.8} vertical />
      <Header x={8.3} y={8.8} rows={6} /><Header x={13.3} y={18.9} rows={2} />
      <Header x={33.1} y={2.3} cols={2} rows={1} />
      <Jumper x={22.3} y={2.4} vertical /><Jumper x={22.3} y={7.5} vertical />
      <Silk x={19} y={6.4} rotate={-90}>ST-LINK</Silk><Silk x={26.6} y={6.4} rotate={-90}>NUCLEO</Silk>
      <Silk x={6.4} y={14} rotate={-90}>SWD</Silk><Silk x={15.2} y={19.5} anchor="start">TX</Silk><Silk x={15.2} y={22} anchor="start">RX</Silk>
      <NucleoMark x={3.4} y={16.2} /><Silk x={3.5} y={20.4}>Nucleo</Silk>
      <rect x={25.8} y={13.4} width={2.6} height={3.2} fill="#5c5753" stroke="#c4c9ce" strokeWidth="0.3" />
      <Qfp x={34.9} y={15.4} size={7} leads={12} />
      <EsdMark x={21.2} y={20.7} />
      <Silk x={51.6} y={1.8} anchor="start" size={1.3}>USB_STLINK</Silk>
      <Soic x={47.4} y={8} w={2} h={2.8} leads={3} rotate={90} /><Soic x={56} y={4.3} w={1.6} h={2.8} leads={2} rotate={90} />
      <rect x={59} y={2.6} width={2.9} height={3.7} rx="0.3" fill="#f7f7f2" stroke="#a3a99f" strokeWidth="0.2" /><Silk x={63.6} y={4.6} rotate={-90}>COM</Silk>
      <Soic x={48} y={16.2} w={1.4} h={1.6} leads={1} /><Soic x={48} y={18.2} w={1.4} h={1.6} leads={1} /><Soic x={48} y={20.1} w={1.4} h={1.6} leads={1} />
      <Soic x={52.6} y={17.2} w={1.8} h={2.8} leads={3} /><Soic x={63.8} y={17.3} w={1.6} h={2.6} leads={3} rotate={90} />
      <Chips parts={MB1360_CHIPS} />
      <TactButton action="B1" x={26.7} y={29.3} cap="#1583d6" /><TactButton action="RESET" x={43.3} y={29.3} cap="#17181a" />
      <Silk x={34} y={29.3} rotate={-90} size={1.9} bold>USER</Silk><Silk x={37.4} y={29.3} rotate={-90} size={1.9} bold>RESET</Silk>
      {/* LD3 and LD4 are 2 mm further right and 0.8 mm lower on the board, where the pin names would cover them. */}
      <Led x={50.3} y={28.1} on={false} color="#4dff5b" /><Silk x={50.3} y={26.9}>LD3</Silk>
      <Led x={53.6} y={28.1} on={on} color="#4dff5b" className="nucleo-ld2" /><Silk x={53.6} y={26.9} bold>{profile.ledLabel}</Silk>
      <Soic x={21.6} y={39} w={3.6} h={6.4} leads={3} rotate={90} /><rect x={20} y={34.8} width={3.2} height={2.2} fill="#c4c9ce" />
      <Header x={33.1} y={39.9} cols={2} rows={1} /><Jumper x={33.1} y={39.9} /><Silk x={34.4} y={43}>IDD</Silk>
      <Header x={42.5} y={36.8} cols={4} rows={2} /><Jumper x={50.12} y={36.8} vertical />
      <Silk x={39.6} y={38.7}>JP2</Silk>
      <rect x={43} y={41.2} width={3} height={3.4} fill="#2a2c30" />
      <Silk className="pin-silk" x={18.4} y={50.9} anchor="start">MB1360</Silk><Silk x={31.6} y={48.8} size={1.9}>STM32 Nucleo-64</Silk>
      <rect x={21.6} y={53.4} width={1.6} height={2.8} fill="#b9a27a" stroke="#c4c9ce" strokeWidth="0.3" /><rect x={20.6} y={59.8} width={2} height={3} fill="#e4e7ea" stroke="#aab0b6" strokeWidth="0.2" />
      <Mcu x={34.9} y={58.2} name={profile.mcuName} core={profile.coreName} />
      <rect x={24.2} y={67.4} width={25.2} height={8.4} fill="#fff" stroke="var(--silk)" strokeWidth="0.25" />
      <Silk x={35.4} y={72.4} size={2.5} bold>{profile.silkscreen}</Silk>
    </Common>
  );
}

const REVISIONS = {
  MB1136: { Art: Mb1136, style: { "--pcb": "#f3f5fa", "--silk": "#1f4fae" } },
  MB1360: { Art: Mb1360, style: { "--pcb": "#e9f3fa", "--silk": "#0f7fc9" } },
};

export function Nucleo64Art({ profile, on, children }: { profile: Nucleo64Profile; on: boolean; children?: ReactNode }) {
  const { Art, style } = REVISIONS[profile.pcb];
  return (
    <svg viewBox={NUCLEO64_VIEW} role="group" aria-label={`${profile.boardName} board`} style={style as CSSProperties}>
      <title>{profile.usbLabel}</title>
      <g transform={PLACE}><Art profile={profile} on={on} /></g>
      {children}
    </svg>
  );
}
