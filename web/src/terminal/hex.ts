import type { TerminalPort } from "./session";

export function parseHex(input: string) {
  const groups = input.trim().split(/\s+/);
  if (groups.some(group => group.length % 2 || !/^[\da-f]+$/i.test(group))) return null;
  return Uint8Array.from(groups.join("").match(/../g)!, pair => parseInt(pair, 16));
}

export function viewport(end: number, limit: number, width: number, rows: number, anchor?: number) {
  const first = Math.floor(Math.max(0, end - limit) / width);
  const total = Math.ceil(end / width) - first;
  const count = Math.min(total, rows);
  const top = anchor === undefined ? total - count :
    Math.max(0, Math.min(total - count, Math.floor(anchor / width) - first));
  return { first, total, top, start: (first + top) * width, count };
}

const digits = Array.from({ length: 256 }, (_, byte) => byte.toString(16).padStart(2, "0"));

export function hexRow(port: TerminalPort, offset: number, width: number) {
  // Eviction can leave holes at the beginning of the first aligned row.
  const skip = Math.max(0, port.position - port.limit - offset);
  const data = port.bytes(offset, width - skip);
  let hex = "";
  let ascii = " ".repeat(skip);
  for (let i = 0; i < width; i++) {
    if (i === 8) hex += " ";
    const byte = data[i - skip];
    hex += (byte === undefined ? "  " : digits[byte]) + " ";
    if (byte !== undefined) ascii += byte >= 32 && byte <= 126 ? String.fromCharCode(byte) : ".";
  }
  return [offset.toString(16).padStart(8, "0") + "  ", hex, " |" + ascii + "|"];
}

export function dump(port: TerminalPort, width: number) {
  const { first, total } = viewport(port.position, port.limit, width, 0);
  return Array.from({ length: total }, (_, i) => hexRow(port, (first + i) * width, width).join("")).join("\n");
}
