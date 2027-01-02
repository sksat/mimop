import { useLayoutEffect, useRef } from "react";
import { Chips, EsdMark, Header, Hole, Jumper, Led, NucleoMark, Qfp, Silk, Soic, TactButton, Usb, type Chip } from "./nucleoArt";

// UM2407 Rev 6 Figures 4 and 6, in millimetres on the 70 x 133.34 mm board.

const CHIPS: Chip[] = [
  ["r", 9.4, 3.2], ["c", 12.2, 1.8], ["c", 12.2, 4], ["r", 13, 11], ["r", 13, 14.4], ["c", 14.6, 19.6], ["c", 16.4, 19.6], ["C", 21, 9.6], ["C", 21.8, 12], ["C", 21.8, 13.6], ["C", 21.8, 15.2], ["C", 21.8, 17.4],
  ["r", 24.4, 5.6], ["r", 25.9, 5.6], ["c", 27.4, 5.6], ["r", 28.9, 5.6], ["c", 32.8, 5.6], ["C", 36.4, 11.6], ["C", 36.4, 13.4], ["R", 36.4, 17], ["R", 36.4, 18.8], ["c", 24, 20.8], ["c", 25.4, 20.8], ["c", 33.6, 20.8], ["c", 35, 20.8], ["r", 31.8, 23],
  ["c", 38.8, 12.2], ["r", 40.2, 12.2], ["c", 41.6, 17.2], ["c", 43, 17.2], ["c", 48.6, 12.2], ["c", 50, 12.2], ["r", 42.4, 2.4], ["c", 43.8, 2.4], ["r", 56.2, 7.2], ["r", 59.4, 7.2], ["r", 62.6, 6.4], ["r", 67, 14.6],
  ["C", 54.6, 24.6], ["c", 57, 24.6], ["r", 63.6, 22.6], ["r", 33.4, 30.9], ["r", 37, 30.9], ["r", 40.7, 30.9], ["C", 15.8, 28.8], ["C", 15.8, 31.6], ["R", 18.8, 35.8], ["C", 18.8, 41], ["r", 23.4, 38.2], ["r", 24.8, 38.2],
  ["c", 24, 48.4], ["C", 26.6, 48.6], ["c", 38.8, 48.4], ["C", 49, 52.6], ["C", 49, 54.4], ["C", 49, 57.8], ["C", 49, 63.4], ["c", 49, 69.4], ["C", 20.6, 62.8], ["C", 20.6, 64.4], ["R", 20.2, 66.4], ["R", 20.2, 68.2], ["R", 20.2, 70], ["C", 20.6, 71.8],
  ["c", 26.4, 77.4], ["r", 28, 77.4], ["r", 30, 77.4], ["c", 33.4, 76.2], ["c", 36.8, 80.4], ["c", 38.4, 80.4], ["c", 41.2, 77.2], ["c", 42.6, 77.2], ["R", 46, 75.6], ["R", 48.6, 75.6], ["c", 47.4, 79], ["c", 48.8, 79],
  ["r", 33, 88.4], ["r", 34.4, 88.4], ["r", 37, 88.4], ["r", 39.4, 88.4], ["r", 40.8, 88.4], ["r", 42.2, 88.4], ["R", 33, 91.6], ["R", 33, 93.2], ["R", 33, 94.8], ["C", 45.4, 92.4], ["R", 43, 95], ["C", 42.4, 97.8], ["C", 33.6, 99.4], ["c", 33, 102.4], ["c", 34.6, 102.4], ["c", 34, 107.2], ["C", 47.8, 104.2],
  ["r", 32, 117.6], ["r", 33.4, 117.6], ["R", 30.4, 120.4], ["r", 49, 113.6], ["C", 26.2, 123.6], ["r", 33.8, 122.8], ["r", 34, 126], ["r", 54.6, 121.6], ["r", 14.4, 125.4],
];

const light = { green: "#74ef73", yellow: "#ffdd44", red: "#ff605b" };

export interface JackProps {
  plugged: boolean;
  mbps: number;
  frames: number;
  open: (anchor: SVGGElement) => void;
}

export interface Nucleo144ArtProps {
  jack?: JackProps;
  mcuName: string;
  coreName: string;
  boardName: string;
  leds: readonly { label: string; pad: string; color: keyof typeof light }[];
  on: (index: number) => boolean;
}

export function Nucleo144Art({ jack, mcuName, coreName, boardName, leds, on }: Nucleo144ArtProps) {
  return (
    <>
      <rect width="70" height="133.34" rx="2" fill="var(--pcb)" stroke="#aab6c4" strokeWidth="0.3" />
      <Hole x={10.9} y={28} /><Hole x={59.1} y={29.2} /><Hole x={44} y={80} /><Hole x={12.1} y={104.2} /><Hole x={57.9} y={104.2} />

      <Usb x={49} top={-1.6} w={7.8} h={6} />
      <Silk x={43.6} y={7.4}>USB PWR</Silk>
      <Header x={3.4} y={3.9} rows={2} kind="pads" /><Header x={66.7} y={3.9} rows={2} kind="pads" />
      <Header x={17.3} y={2.4} cols={4} rows={1} kind="pads" /><Silk x={21} y={5.9}>STLK</Silk>
      <Header x={30} y={2.4} cols={2} rows={1} />
      <rect x={56} y={2} width={3} height={3.8} rx="0.3" fill="#f7f7f2" stroke="#a3a99f" strokeWidth="0.2" /><Silk x={57.5} y={1.5}>COM</Silk>
      <Led x={62.6} y={3.4} on={false} color={light.red} />

      <rect x={3.4} y={9.4} width={6.4} height={9.6} fill="#1b1c1f" /><path d="M5.2 11.2V17.4M8 11.2V17.4" stroke="#c9a04a" strokeWidth="0.8" strokeDasharray="0.5 0.77" />
      <rect x={5.2} y={8} width={2.8} height={1.4} fill="#c4c9ce" /><rect x={5.2} y={19} width={2.8} height={1.4} fill="#c4c9ce" />
      <Silk x={6.6} y={22.4}>MIPI10</Silk>
      <Soic x={16.4} y={11.6} w={1.8} h={2.4} leads={3} /><Soic x={16.4} y={16.4} w={2.6} h={2.6} leads={4} />
      <rect x={24.3} y={8.4} width={10} height={10} rx="0.3" fill="#25272b" stroke="#111215" strokeWidth="0.2" />
      <text x={29.3} y={13} textAnchor="middle" fontSize="1.5" fill="#c7ccd1" fontFamily="sans-serif">STM32F723</text>
      <rect x={35.6} y={8.6} width={9.4} height={2.2} fill="var(--silk)" /><text x={40.3} y={10.3} textAnchor="middle" fontSize="1.5" fontWeight="700" fill="var(--pcb)" fontFamily="sans-serif">ST-LINK V3</text>
      <rect x={28} y={22} width={2.4} height={2} fill="#d8c79a" stroke="#c4c9ce" strokeWidth="0.3" />
      <Soic x={41} y={4.8} w={2.4} h={2} leads={3} /><Soic x={46.4} y={14.4} w={2} h={2.8} leads={3} />

      <rect x={49.8} y={8.8} width={18.8} height={12.2} fill="none" stroke="var(--silk)" strokeWidth="0.25" />
      <Header x={57} y={11} cols={2} rows={4} /><Jumper x={57} y={11} />
      {["STLINK", "VIN", "EXT", "CHGR"].map((name, i) => <Silk key={name} x={55.2} y={11.5 + i * 2.54} size={1.3} anchor="end">{name}</Silk>)}
      <Led x={65.8} y={12} on={false} color={light.green} /><Silk x={64} y={19.6} size={1.3}>5V PWR</Silk>
      <Qfp x={59.6} y={24.4} size={2.8} leads={5} /><rect x={66} y={21.6} width={1.7} height={7.4} fill="#b88d35" />

      <Soic x={21.6} y={29.4} w={3.8} h={6.4} leads={3} /><rect x={23.8} y={27.8} width={2} height={3.2} fill="#c4c9ce" />
      <Silk x={27.8} y={33} size={1.3}>5V_VIN</Silk>
      <Qfp x={21} y={38.4} size={2.8} leads={5} />
      <rect x={31} y={24.6} width={12.2} height={11} fill="none" stroke="var(--silk)" strokeWidth="0.25" />
      {leds.map(({ label, pad, color }, i) => {
        const x = 40.7 - i * 3.6;
        return (
          <g key={label}>
            <Led x={x} y={28} on={on(i)} color={light[color]} label={label} />
            <Silk x={x} y={26.4} size={1.5} bold>{label}</Silk><title>{`${label} · ${pad}`}</title>
          </g>
        );
      })}
      <Silk x={37.1} y={34.6} size={1.5}>User LEDs</Silk>
      <EsdMark x={47.6} y={25.4} size={6.6} />

      <Header x={10.9} y={31.6} rows={2} /><Jumper x={10.9} y={31.6} vertical />
      <Header x={33} y={38.4} cols={3} rows={1} /><Jumper x={35.54} y={38.4} /><Header x={33} y={41} cols={2} rows={1} /><Jumper x={33} y={41} />
      <Silk x={34.4} y={44.2}>VDD_MCU</Silk>
      <Header x={42.4} y={40.6} cols={2} rows={1} /><Jumper x={42.4} y={40.6} /><Silk x={43.4} y={43.8} size={1.3}>RMII TXD1</Silk>

      {[45, 135, 225, 315].map((angle) =>
        <rect key={angle} x="-1.3" y="-15.6" width="2.6" height="1.1" fill="#c9b98a" transform={`translate(35.2 62.2) rotate(${angle})`} />)}
      <Qfp x={35.2} y={62.2} size={20} leads={36}>
        <g fill="#dfe3e6" textAnchor="middle" fontFamily="sans-serif">
          <text y="-0.8" fontSize="2.5" fontWeight="600">{mcuName}</text>
          <text y="2.6" fontSize="2.1">{coreName}</text>
        </g>
        <circle cx="7.6" cy="7.6" r="1" fill="#17181b" />
      </Qfp>

      <rect x={28.4} y={79.6} width={3.4} height={1.6} fill="#d8c79a" stroke="#c4c9ce" strokeWidth="0.3" />
      <Qfp x={37.8} y={94.6} size={4.4} leads={6} /><Soic x={38} y={101.4} w={3} h={2.6} leads={4} rotate={90} />
      <Soic x={41.4} y={110.8} w={7} h={12} leads={8} rotate={90} />
      <rect x={17} y={102.6} width={9} height={17.6} fill="#fff" stroke="var(--silk)" strokeWidth="0.25" />
      <Silk x={22.2} y={111.4} size={1.85} bold rotate={-90}>{boardName.replace("ST ", "").toUpperCase()}</Silk>
      <NucleoMark x={12} y={112.4} size={6.4} /><Silk x={12} y={118.2} size={2}>Nucleo</Silk>
      <Silk x={56} y={111} size={2.2} bold>STM32H7</Silk><Silk x={56} y={114.4} size={1.8}>MB1364</Silk>

      <Chips parts={CHIPS} />
      <Header x={3.4} y={123.3} cols={2} rows={1} kind="pads" /><Header x={64.2} y={123.3} cols={2} rows={1} kind="pads" />
      <TactButton action="B1" x={7.8} y={128.2} cap="#1f7fd6" /><TactButton action="RESET" x={62.6} y={128.2} cap="#17181a" />
      <Silk x={7.8} y={132.8} bold>USER</Silk><Silk x={62.6} y={132.8} bold>RESET</Silk>
      <Soic x={21} y={121.8} w={2.6} h={2.6} leads={4} /><Soic x={28.6} y={122.6} w={2} h={2.4} leads={3} />
      <Usb x={21} top={128.9} w={7.8} h={6} up={false} /><Silk x={21} y={127.6} size={1.3}>USER USB</Silk>
      <Led x={28.2} y={130.4} on={false} color={light.red} /><Led x={32.4} y={130.4} on={false} color={light.green} />
      <Rj45 jack={jack} />
    </>
  );
}

function Rj45({ jack }: { jack?: JackProps }) {
  const mbps = jack?.mbps ?? 0;
  const frames = jack?.frames ?? 0;
  const previous = useRef(frames);
  const traffic = useRef<SVGRectElement>(null);
  useLayoutEffect(() => {
    const light = traffic.current?.classList;
    if (!mbps || frames < previous.current) light?.remove("ethernet-activity");
    else if (frames > previous.current) light?.add("ethernet-activity");
    previous.current = frames;
  }, [frames, mbps]);
  const label = "Ethernet connector, " + (mbps ? `link up at ${mbps} Mbps` : "link down");
  return (
    <g data-jack="" className={jack && "board-switch"} role={jack && "button"}
      aria-disabled={jack ? false : undefined} aria-label={jack && label} tabIndex={jack && 0}
      onClick={event => jack?.open(event.currentTarget)}
      onKeyDown={event => {
        if (!jack || (event.key !== "Enter" && event.key !== " ")) return;
        event.preventDefault();
        if (!event.repeat) jack.open(event.currentTarget);
      }}>
      {jack && <title>{label}</title>}
      <rect x={36.4} y={122} width={16.2} height={16.4} rx="0.4" fill="#c9c7be" stroke="#8d8b83" strokeWidth="0.3" />
      <path d="M38.4 123.6V136.8M50.6 123.6V136.8" stroke="#a5a399" strokeWidth="0.4" />
      <path d="M41.4 138.4V134.2H42.8V132.8H46.2V134.2H47.6V138.4Z" fill="#2a2b2d" />
      <path d="M42.6 137.8V135.4M44 137.8V135.4M45.4 137.8V135.4M46.6 137.8V135.4" stroke="#c9a04a" strokeWidth="0.35" />
      {/* UM2407 Rev 6 Fig. 15, LAN8742A §3.8.1: LED1 link/activity, LED2 100 Mbps. */}
      <rect x="37" y="136" width="3" height="2" rx=".3" data-lit={!!mbps}
        ref={traffic} onAnimationEnd={event => event.currentTarget.classList.remove("ethernet-activity")}
        fill={mbps ? light.green : "#304738"} />
      <rect x="49" y="136" width="3" height="2" rx=".3" data-lit={mbps === 100}
        fill={mbps === 100 ? light.yellow : "#514932"} />
      {jack?.plugged && <g className="ethernet-plug">
        <path className="ethernet-cable" d="M44.5 142 Q44.5 148 51 148" fill="none" stroke="#2564ad" strokeWidth="4" strokeLinecap="round" />
        <rect x="40.5" y="135" width="8" height="7" rx=".6" fill="#b5dbed" stroke="#53738b" strokeWidth=".3" />
        <path d="M41 139h7l-.8 5h-5.4Z" fill="#2564ad" />
        <path d="M42 140h5m-5 1h5m-5 1h5" stroke="#84bbec" strokeWidth=".4" />
      </g>}
      <Silk x={44.5} y={121.4} size={1.3}>ETHERNET</Silk>
    </g>
  );
}
