import { registeredBoard } from "../nativeBoard";
import type { Board } from "../wasm";

export class StateEnvelopeError extends Error {
  name = "StateEnvelopeError";
}

export interface StateEnvelopeHeader {
  stateId: string;
  board: Board | null;
  codec: number;
  fingerprint: string | null;
  storedLen: number;
  decompressedLen: number;
}

const boardIds: Record<string, Board> = {
  "rp-pico": "pico", "rp-pico2": "pico2", "xiao-rp2040": "xiao-rp2040",
  "xiao-rp2350": "xiao-rp2350", "arduino-uno": "arduino-uno", "nucleo-f411re": "nucleo-f411re",
  "nucleo-f446re": "nucleo-f446re", "nucleo-g071rb": "nucleo-g071rb",
  "nucleo-l476rg": "nucleo-l476rg",
  "nucleo-h743zi2": "nucleo-h743zi2",
  "nucleo-h753zi": "nucleo-h753zi",
  "blue-pill": "blue-pill",
  "xiao-ch32x035": "xiao-ch32x035",
  "nrf52840-dk": "nrf52840-dk", "xiao-nrf52840": "xiao-nrf52840",
};

const magic = new TextEncoder().encode("MIMOPSAV");

const controls = new TextEncoder().encode("MIMOPCT1");
export function hasStateMagic(bytes: Uint8Array): boolean {
  return controls.every((byte,index)=>bytes[index]===byte) || magic.every((byte, index) => bytes[index] === byte);
}

export function peekStateEnvelope(bytes: Uint8Array): StateEnvelopeHeader {
  if (controls.every((byte,index)=>bytes[index]===byte)) {
    bytes = bytes.subarray(10 + bytes[8] + 256 * bytes[9]);
    if (!magic.every((byte,index)=>bytes[index]===byte)) throw new StateEnvelopeError("Invalid controls snapshot.");
  }
  let pos = 0;
  const take = (count: number): Uint8Array => {
    if (pos + count > bytes.length) throw new StateEnvelopeError("Truncated snapshot envelope.");
    const value = bytes.subarray(pos, pos + count);
    pos += count;
    return value;
  };
  const u8 = () => take(1)[0];
  const u16 = () => { const value = take(2); return new DataView(value.buffer, value.byteOffset, 2).getUint16(0, true); };
  const u64 = () => {
    const value = take(8);
    const length = new DataView(value.buffer, value.byteOffset, 8).getBigUint64(0, true);
    return length > BigInt(Number.MAX_SAFE_INTEGER) ? Infinity : Number(length);
  };
  if (!hasStateMagic(take(magic.length))) throw new StateEnvelopeError("Bad snapshot envelope magic.");
  const version = u16();
  if (version !== 2) throw new StateEnvelopeError(`Unsupported snapshot envelope version ${version}.`);
  const codec = u8();
  if (codec !== 1 && codec !== 2) throw new StateEnvelopeError(`Unsupported snapshot codec ${codec}.`);
  take(4);
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let stateId: string;
  try { stateId = decoder.decode(take(u16())); } catch { throw new StateEnvelopeError("Invalid snapshot id."); }
  take(u16());
  take(u16());
  const flag = u8();
  if (flag !== 0 && flag !== 1) throw new StateEnvelopeError("Invalid snapshot fingerprint flag.");
  const fingerprint = flag === 1 ? Array.from(take(32), (byte) => byte.toString(16).padStart(2, "0")).join("") : null;
  const storedLen = u64();
  const decompressedLen = u64();
  if (storedLen > bytes.length - pos - 4 || storedLen < 0) throw new StateEnvelopeError("Truncated snapshot payload.");
  return { stateId, board: Object.hasOwn(boardIds, stateId) ? boardIds[stateId] : registeredBoard(stateId) ? stateId : null, codec, fingerprint, storedLen, decompressedLen };
}
