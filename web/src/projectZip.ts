import { deflateRaw, inflateRaw } from "./share/compression";

export function hasZipMagic(bytes: Uint8Array) {
  return bytes[0] === 0x50 && bytes[1] === 0x4b && bytes[2] === 3 && bytes[3] === 4;
}

const MiB = 1024 * 1024;
export const MAX_ARCHIVE = 18 * MiB;
const MAX_TOTAL = 16 * MiB,
  MAX_FILE = 8 * MiB,
  MAX_COUNT = 32,
  RATIO = 200;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

function check(ok: unknown, message = "Invalid or unsupported project ZIP."): asserts ok {
  if (!ok) throw Error(message);
}
function path(name: string) {
  check(
    !/[\\:\0]/.test(name) && name.split("/").every((s) => s && s !== "." && s !== ".."),
    "Invalid project path.",
  );
  check(encoder.encode(name).length <= 1024);
}
function checkSize(size: number, total: number) {
  check(size <= MAX_FILE && total <= MAX_TOTAL, "Project files are too large.");
}
function crc32(bytes: Uint8Array) {
  let crc = -1;
  for (const byte of bytes) {
    crc ^= byte;
    for (let bit = 0; bit < 8; bit++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  return ~crc >>> 0;
}

// PKWARE APPNOTE §4.3.7, §4.3.12, §4.3.16. Single disk, stored or raw DEFLATE.
export async function readZip(bytes: Uint8Array) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const u16 = (i: number) => view.getUint16(i, true),
    u32 = (i: number) => view.getUint32(i, true);
  const end = bytes.length - 22;
  check(
    end >= 0 && bytes.length <= MAX_ARCHIVE && u32(end) === 0x06054b50 && !u32(end + 4) && !u16(end + 20),
  );
  const count = u16(end + 10),
    directory = u32(end + 16);
  check(count <= MAX_COUNT && count === u16(end + 8) && directory + u32(end + 12) === end);
  const files = new Map<string, Uint8Array>();
  let i = directory,
    total = 0;
  for (let n = 0; n < count; n++) {
    check(i + 46 <= end && u32(i) === 0x02014b50 && !u16(i + 34));
    const flags = u16(i + 8),
      method = u16(i + 10),
      crc = u32(i + 16);
    const compressed = u32(i + 20),
      size = u32(i + 24),
      len = u16(i + 28),
      local = u32(i + 42);
    check((flags & ~0x80e) === 0 && (method === 0 || method === 8));
    checkSize(size, (total += size));
    check(size <= compressed * RATIO, "Excessive ZIP compression ratio.");
    check(
      local + 30 <= directory &&
        u32(local) === 0x04034b50 &&
        u16(local + 6) === flags &&
        u16(local + 8) === method &&
        u16(local + 26) === len,
    );
    if (!(flags & 8))
      check(u32(local + 14) === crc && u32(local + 18) === compressed && u32(local + 22) === size);
    const start = local + 30 + len + u16(local + 28);
    check(start + compressed <= directory && i + 46 + len <= end);
    const name = decoder.decode(bytes.subarray(i + 46, i + 46 + len));
    path(name);
    check(name === decoder.decode(bytes.subarray(local + 30, local + 30 + len)));
    check(!files.has(name), "Duplicate ZIP entry.");
    const data = bytes.subarray(start, start + compressed);
    const file = method === 8 ? await inflateRaw(data, size, "project file") : data;
    check(file.length === size && crc32(file) === crc);
    files.set(name, file);
    i += 46 + len + u16(i + 30) + u16(i + 32);
  }
  check(i === end);
  return files;
}

export async function writeZip(files: Map<string, Uint8Array>) {
  check(files.size <= MAX_COUNT);
  const chunks: Uint8Array[] = [],
    directory: Uint8Array[] = [];
  let offset = 0,
    total = 0;
  for (const [name, bytes] of files) {
    path(name);
    checkSize(bytes.length, (total += bytes.length));
    const label = encoder.encode(name),
      crc = crc32(bytes);
    const packed = await deflateRaw(bytes);
    const compress = packed.length < bytes.length && bytes.length <= packed.length * RATIO;
    const data = compress ? packed : bytes;
    function header(central: boolean) {
      const length = central ? 46 : 30;
      const h = new DataView(new ArrayBuffer(length + label.length));
      h.setUint32(0, central ? 0x02014b50 : 0x04034b50, true);
      if (central) {
        h.setUint16(4, 20, true);
        h.setUint32(42, offset, true);
      }
      const base = central ? 6 : 4;
      h.setUint16(base, 20, true);
      h.setUint16(base + 2, 0x800, true);
      h.setUint16(base + 4, compress ? 8 : 0, true);
      h.setUint16(base + 8, 33, true);
      h.setUint32(base + 10, crc, true);
      h.setUint32(base + 14, data.length, true);
      h.setUint32(base + 18, bytes.length, true);
      h.setUint16(base + 22, label.length, true);
      const out = new Uint8Array(h.buffer);
      out.set(label, length);
      return out;
    }
    const local = header(false);
    chunks.push(local, data);
    directory.push(header(true));
    offset += local.length + data.length;
  }
  const size = directory.reduce((n, h) => n + h.length, 0);
  const out = new Uint8Array(offset + size + 22);
  const end = new DataView(out.buffer, offset + size);
  end.setUint32(0, 0x06054b50, true);
  end.setUint16(8, files.size, true);
  end.setUint16(10, files.size, true);
  end.setUint32(12, size, true);
  end.setUint32(16, offset, true);
  let i = 0;
  for (const chunk of [...chunks, ...directory]) {
    out.set(chunk, i);
    i += chunk.length;
  }
  return out;
}
