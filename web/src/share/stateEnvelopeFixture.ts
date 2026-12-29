export function stateEnvelope(id = "rp-pico", codec = 1, payload = new Uint8Array([7])): Uint8Array {
  const bytes: number[] = [...new TextEncoder().encode("MIMOPSAV"), 2, 0, codec, 1, 0, 0, 0];
  const field = (value: string) => { const data = [...new TextEncoder().encode(value)]; bytes.push(data.length, 0, ...data); };
  field(id);
  field("");
  field("0.1");
  bytes.push(1, ...Array(32).fill(0xab));
  const length = payload.length;
  const u64 = Array.from({ length: 8 }, (_, i) => Math.floor(length / 2 ** (8 * i)) & 255);
  bytes.push(...u64, ...u64, ...payload, 0, 0, 0, 0);
  return Uint8Array.from(bytes);
}
