export type Kind = "code" | "constants" | "initial" | "data" | "zero" | "noinit" | "stack" | "heap";

export interface Part {
  kind: Kind;
  start: number;
  size: number;
}

const ALLOC = 2, WRITE = 1, EXEC = 4, TLS = 0x400, NOBITS = 8, PT_LOAD = 1;

/**
 * What an ELF file puts at which address. Initialized data appears twice: in
 * RAM, and where the file stores its initial values. Returns nothing for a
 * file without section headers rather than guessing from the segments.
 */
export function elfParts(bytes: Uint8Array): Part[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (bytes.length < 52 || view.getUint32(0) !== 0x7f45_4c46 || bytes[4] !== 1 || bytes[5] !== 1) return [];
  const u16 = (at: number) => view.getUint16(at, true);
  const u32 = (at: number) => view.getUint32(at, true);
  try {
    const loads = Array.from({ length: u16(44) }, (_, i) => u32(28) + i * u16(42))
      .filter(at => u32(at) === PT_LOAD)
      .map(at => ({ vaddr: u32(at + 8), paddr: u32(at + 12), filesz: u32(at + 16) }));
    const sections = Array.from({ length: u16(48) }, (_, i) => u32(32) + i * u16(46));
    const names = sections.length > 0 ? u32(sections[u16(50)] + 16) : 0;
    const nameAt = (offset: number) => {
      const start = names + offset;
      return new TextDecoder().decode(bytes.subarray(start, bytes.indexOf(0, start)));
    };
    return sections.flatMap(at => {
      const flags = u32(at + 8), start = u32(at + 12), size = u32(at + 20);
      const empty = u32(at + 4) === NOBITS;
      if (!(flags & ALLOC) || size === 0 || (empty && flags & TLS)) return [];
      const parts: Part[] = [{ kind: kindOf(nameAt(u32(at)), flags, empty), start, size }];
      const load = empty ? undefined : loads.find(l => start >= l.vaddr && start < l.vaddr + l.filesz);
      if (load && load.paddr !== load.vaddr) {
        parts.push({ kind: flags & EXEC ? "code" : "initial", start: load.paddr + start - load.vaddr, size });
      }
      return parts;
    });
  } catch (error) {
    if (error instanceof RangeError) return [];
    throw error;
  }
}

function kindOf(name: string, flags: number, empty: boolean): Kind {
  // Only sections that reserve the memory itself: Zephyr's _k_heap_area, for
  // one, holds descriptors.
  if (/^\.?stack/i.test(name)) return "stack";
  if (/^\.?heap/i.test(name)) return "heap";
  if (name === "._user_heap_stack") return "noinit";
  if (flags & EXEC) return "code";
  if (!(flags & WRITE)) return "constants";
  if (!empty) return "data";
  return /no_?init|uninit/i.test(name) ? "noinit" : "zero";
}
