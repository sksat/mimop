import { useContext, type ReactNode } from "react";
import { BoardButton } from "./BoardButton";
import { NucleoInputs } from "./pinInput";

// Parts shared by the Nucleo drawings. All coordinates are millimetres from the board's top left corner.

const PITCH = 2.54;

export function Silk({ x, y, size = 1.5, anchor = "middle", bold, rotate, className, children }: {
  x: number; y: number; size?: number; anchor?: "start" | "middle" | "end"; bold?: boolean; rotate?: number; className?: string; children: ReactNode;
}) {
  return (
    <text className={className} x={x} y={y} fontSize={size} textAnchor={anchor} fontFamily="sans-serif" fontWeight={bold ? 700 : 500}
      fill="var(--silk)" transform={rotate ? `rotate(${rotate} ${x} ${y})` : undefined}>{children}</text>
  );
}

export function Hole({ x, y, r = 1.6 }: { x: number; y: number; r?: number }) {
  return <circle cx={x} cy={y} r={r} fill="#222228" stroke="#b9c3cf" strokeWidth="0.2" />;
}

/** A pin header whose first pin is at (x, y). `pads` is an unpopulated footprint. */
export function Header({ x, y, cols = 1, rows, kind = "male" }: {
  x: number; y: number; cols?: number; rows: number; kind?: "male" | "female" | "pads";
}) {
  const pins = Array.from({ length: cols * rows }, (_, i) => [x + (i % cols) * PITCH, y + Math.floor(i / cols) * PITCH]);
  return (
    <g>
      {kind !== "pads" && <rect x={x - 1.27} y={y - 1.27} width={cols * PITCH} height={rows * PITCH} rx="0.25" fill="#1b1c1f" />}
      {pins.map(([px, py]) => kind === "pads"
        ? <circle key={`${px},${py}`} cx={px} cy={py} r="0.68" fill="#f8f5ea" stroke="#c9a04a" strokeWidth="0.42" />
        : <g key={`${px},${py}`}>
            <rect x={px - 0.95} y={py - 0.95} width="1.9" height="1.9" rx="0.3" fill={kind === "male" ? "#2c2d31" : "#26272b"} />
            <rect x={px - 0.36} y={py - 0.36} width="0.72" height="0.72" fill={kind === "male" ? "#d9b45c" : "#050506"} />
          </g>)}
    </g>
  );
}

/** A jumper cap over `length` pins of a header, along x or y. */
export function Jumper({ x, y, vertical, length = 2 }: { x: number; y: number; vertical?: boolean; length?: number }) {
  const long = (length - 1) * PITCH + 2.3;
  return (
    <g>
      <rect x={x - 1.15} y={y - 1.15} width={vertical ? 2.3 : long} height={vertical ? long : 2.3} rx="0.35" fill="#0c0d0f" stroke="#3b3d42" strokeWidth="0.15" />
      <rect x={vertical ? x - 0.35 : x + 0.3} y={vertical ? y + 0.3 : y - 0.35} width={vertical ? 0.7 : long - 2.9} height={vertical ? long - 2.9 : 0.7} fill="#c8a24e" />
    </g>
  );
}

/** A quad flat package. `size` is the body, `leads` the count on each side. */
export function Qfp({ x, y, size, leads, children }: { x: number; y: number; size: number; leads: number; children?: ReactNode }) {
  const pitch = (size * 0.88) / leads;
  const half = size / 2;
  const row = `M${-half * 0.88 + pitch * 0.25} ${-half - 0.5}H${half * 0.88}`;
  return (
    <g transform={`translate(${x} ${y})`}>
      {[0, 90, 180, 270].map((angle) => (
        <path key={angle} d={row} transform={`rotate(${angle})`} stroke="#aeb4ba" strokeWidth="1.1" strokeDasharray={`${pitch / 2} ${pitch / 2}`} />
      ))}
      <rect x={-half} y={-half} width={size} height={size} rx="0.35" fill="#25272b" stroke="#111215" strokeWidth="0.2" />
      <circle cx={-half + 1} cy={-half + 1} r="0.4" fill="#4a4d53" />
      {children}
    </g>
  );
}

/** A small IC with leads on its left and right. */
export function Soic({ x, y, w, h, leads, rotate = 0 }: { x: number; y: number; w: number; h: number; leads: number; rotate?: number }) {
  const pitch = h / leads;
  return (
    <g transform={`translate(${x} ${y}) rotate(${rotate})`}>
      <path d={[-1, 1].map((side) => `M${side * (w / 2 + 0.4)} ${-h / 2 + pitch * 0.25}V${h / 2}`).join("")}
        stroke="#b4bac0" strokeWidth="0.9" strokeDasharray={`${pitch / 2} ${pitch / 2}`} />
      <rect x={-w / 2} y={-h / 2} width={w} height={h} rx="0.2" fill="#232529" />
    </g>
  );
}

export function TactButton({ x, y, cap, action }: { action: "B1" | "RESET"; x: number; y: number; cap: string }) {
  const input = useContext(NucleoInputs);
  return (
    <g transform={`translate(${x} ${y})`}>
      <BoardButton action={action} input={input} box={[-3.1, -3.1, 6.2, 6.2]}>
        <path d="M-4.6 -2.2H4.6M-4.6 2.2H4.6" stroke="#b7bdc4" strokeWidth="1.2" />
        <rect x="-3.1" y="-3.1" width="6.2" height="6.2" rx="0.5" fill="#2a2c30" stroke="#141518" strokeWidth="0.2" />
        {[-2.3, 2.3].flatMap((cx) => [-2.3, 2.3].map((cy) => <circle key={`${cx},${cy}`} cx={cx} cy={cy} r="0.45" fill="#111214" />))}
        <circle r="2.05" fill={cap} stroke="#0b0c0e" strokeOpacity="0.45" strokeWidth="0.35" />
        <ellipse cx="-0.5" cy="-0.6" rx="0.9" ry="0.6" fill="#fff" opacity="0.18" />
      </BoardButton>
    </g>
  );
}

/** A USB shell hanging over the edge at its centre x; `up` is the direction it faces. */
export function Usb({ x, top, w, h, up = true }: { x: number; top: number; w: number; h: number; up?: boolean }) {
  const lip = up ? top : top + h - 0.9;
  return (
    <g>
      <rect x={x - w / 2 - 0.9} y={top + h * 0.35} width={w + 1.8} height={h * 0.4} fill="#a7adb3" />
      <rect x={x - w / 2} y={top} width={w} height={h} rx="0.4" fill="#d3d7da" stroke="#8d949b" strokeWidth="0.25" />
      <rect x={x - w / 2} y={lip} width={w} height="0.9" fill="#eceef0" stroke="#8d949b" strokeWidth="0.15" />
      <path d={`M${x - w * 0.22} ${top + h * 0.35}v${h * 0.3}M${x + w * 0.22} ${top + h * 0.35}v${h * 0.3}`} stroke="#7d848b" strokeWidth="0.6" />
    </g>
  );
}

/** Resistors (`r`) and capacitors (`c`); an upper-case letter lies along x. */
export type Chip = readonly [kind: "r" | "c" | "R" | "C", x: number, y: number];

export function Chips({ parts }: { parts: readonly Chip[] }) {
  return (
    <g>
      {parts.map(([kind, x, y]) => {
        const flat = kind === "R" || kind === "C";
        return (
          <g key={`${x},${y}`} transform={`translate(${x} ${y})${flat ? " rotate(90)" : ""}`}>
            <rect x="-0.45" y="-0.9" width="0.9" height="1.8" fill="#cfd4d8" />
            <rect x="-0.45" y="-0.5" width="0.9" height="1" fill={kind.toLowerCase() === "r" ? "#25272b" : "#b58f60"} />
          </g>
        );
      })}
    </g>
  );
}

export function Led({ x, y, on, color, className, label }: {
  x: number; y: number; on: boolean; color: string; className?: string; label?: string;
}) {
  return (
    <g data-led={label} data-on={label && on}>
      <rect x={x - 0.7} y={y - 1.3} width="1.4" height="2.6" rx="0.15" fill="#c9ced2" />
      <rect className={className} x={x - 0.7} y={y - 0.85} width="1.4" height="1.7" rx="0.2"
        style={on ? { fill: color, filter: `drop-shadow(0 0 1.2px ${color}) drop-shadow(0 0 2.4px ${color})` } : { fill: "#efe6c4" }}
        stroke="#7c7f77" strokeWidth="0.12" />
    </g>
  );
}

export function EsdMark({ x, y, size = 6 }: { x: number; y: number; size?: number }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${size / 6})`}>
      <path d="M0 -2.9L3.2 2.6H-3.2Z" fill="var(--silk)" stroke="var(--silk)" strokeWidth="0.4" strokeLinejoin="round" />
      <path d="M-1.9 1.5C-0.9 0 0.6 0 1.7 1.1M-0.6 -0.6L2.2 2.3" fill="none" stroke="var(--pcb)" strokeWidth="0.55" />
    </g>
  );
}

/** The five linked rings printed next to "Nucleo". */
export function NucleoMark({ x, y, size = 4 }: { x: number; y: number; size?: number }) {
  return (
    <g transform={`translate(${x} ${y}) scale(${size / 4})`} fill="none" stroke="var(--silk)" strokeWidth="0.5">
      {[[0, 0], [-1.3, 0], [1.3, 0], [-0.65, -1.15], [0.65, -1.15], [-0.65, 1.15], [0.65, 1.15]].map(([cx, cy]) =>
        <circle key={`${cx},${cy}`} cx={cx} cy={cy} r="0.55" />)}
    </g>
  );
}
