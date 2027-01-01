export interface HeaderPosition {
  pin: number;
  label: string;
  pad?: string;
  gpio?: number;
}

export const padName = (gpio: number) => `P${String.fromCharCode(65 + (gpio >>> 4))}${gpio & 15}`;
export const padIndex = (pad: string) => "ABCDEFGH".indexOf(pad[1]) * 16 + Number(pad.slice(2));

/** Parses pin names in physical order, odd and even in turn on a double-row header. */
export function header(rows: string): HeaderPosition[] {
  return rows.trim().split(/\s+/).map((entry, index) => {
    const [label, signal] = entry.split("/");
    const pad = signal ?? (/^P[A-H]\d+$/.test(label) ? label : undefined);
    const gpio = pad && /^P[A-H]/.test(pad)
      ? padIndex(pad) : undefined;
    return { pin: index + 1, label, pad, gpio };
  });
}
