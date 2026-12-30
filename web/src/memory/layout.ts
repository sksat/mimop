import type { Kind, Part } from "./elf";
import type { Region } from "./regions";

/** Alignment padding between sections is not worth a row of its own. */
const PADDING = 256;

export interface Block {
  kind: Kind | "free";
  start: number;
  size: number;
}

export interface RegionUse {
  region: Region;
  used: number;
  /** Covers the region without holes, lowest address first. */
  blocks: Block[];
}

function normalize(address: number, region: Region) {
  const { alias } = region;
  return alias !== undefined && address >= alias && address < alias + region.size
    ? address - alias + region.base : address;
}

export function offsetIn(region: Region, address: number): number | null {
  const offset = normalize(address, region) - region.base;
  return offset >= 0 && offset < region.size ? offset : null;
}

export function regionUse(region: Region, parts: Part[]): RegionUse {
  const inside = parts
    .filter(part => offsetIn(region, part.start) !== null)
    .map(part => ({
      ...part, start: normalize(part.start, region),
      // A writable section that stays in flash is read there, not written.
      kind: region.flash && part.kind === "data" ? "constants" as const : part.kind,
    }))
    .sort((a, b) => a.start - b.start);
  const end = region.base + region.size;
  const blocks: Block[] = [];
  let at = region.base;
  let used = 0;
  for (const part of inside) {
    const start = Math.max(at, part.start);
    const stop = Math.min(end, part.start + part.size);
    if (stop <= start) continue;
    used += stop - start;
    const last = blocks.at(-1);
    if (start - at > PADDING || (!last && start > at)) blocks.push({ kind: "free", start: at, size: start - at });
    else if (last) last.size += start - at;
    const previous = blocks.at(-1);
    if (previous?.kind === part.kind) previous.size += stop - start;
    else blocks.push({ kind: part.kind, start, size: stop - start });
    at = stop;
  }
  if (at < end) blocks.push({ kind: "free", start: at, size: end - at });
  return { region, used, blocks };
}

const LABELLED = 34;
const FREE = 40;

/** Heights in pixels: free space is folded, the rest grows with its size. */
export function blockHeights(blocks: Block[], total: number): number[] {
  const free = blocks.filter(block => block.kind === "free").length;
  const used = blocks.length - free;
  if (used === 0) return blocks.map(() => total);
  const sum = blocks.reduce((n, block) => n + (block.kind === "free" ? 0 : block.size), 0);
  const rest = Math.max(0, total - free * FREE - used * LABELLED);
  return blocks.map(block => block.kind === "free" ? FREE : LABELLED + rest * block.size / sum);
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  return kb >= 1024 && kb % 1024 === 0 ? `${kb / 1024} MB` : `${kb >= 100 || Number.isInteger(kb) ? Math.round(kb) : kb.toFixed(1)} KB`;
}
