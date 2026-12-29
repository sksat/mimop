export interface HeaderPosition {
  pin: number;
  label: string;
  pad?: string;
  gpio?: number;
}

export const padName = (gpio: number) => `P${"ABCD"[gpio >>> 4]}${gpio & 15}`;

/** Parses pin names in physical order, odd and even in turn on a double-row header. */
export function header(rows: string): HeaderPosition[] {
  return rows.trim().split(/\s+/).map((entry, index) => {
    const [label, signal] = entry.split("/");
    const pad = signal ?? (/^P[A-H]\d+$/.test(label) ? label : undefined);
    const gpio = pad && /^P[A-D]/.test(pad)
      ? "ABCD".indexOf(pad[1]) * 16 + Number(pad.slice(2)) : undefined;
    return { pin: index + 1, label, pad, gpio };
  });
}
