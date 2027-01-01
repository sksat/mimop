import { useEffect, useMemo } from "react";
import type { Part } from "../memory/elf";
import { blockHeights, formatSize, offsetIn, regionUse, type Block, type RegionUse } from "../memory/layout";
import { nativeBoard } from "../nativeBoard";
import { AVR_DATA, BOARD_MEMORY } from "../memory/regions";
import type { Board } from "../wasm";
import { parseDebugSnapshot } from "./debugSnapshot";
import "./memory-map.css";

const labels: Record<Block["kind"], string> = {
  code: "Code", constants: "Constants", initial: "Initial data", data: "Data", zero: "Zeroed data (bss)",
  noinit: "Uninitialized", stack: "Stack", heap: "Heap", free: "Free",
};
const HEIGHT = 320;

interface Mark { name: string; address: number }

const hex = (value: number) => `0x${(value >>> 0).toString(16).toUpperCase().padStart(8, "0")}`;

/** Flash and RAM of the board as columns, with the addresses going up. */
export function MemoryMap({ board, parts, debugSnapshotRaw, subscribe, unsubscribe }: {
  board: Board;
  /** Null when no ELF file describes what is loaded. */
  parts: Part[] | null;
  debugSnapshotRaw: string | null;
  subscribe: () => void;
  unsubscribe: () => void;
}) {
  useEffect(() => {
    subscribe();
    return unsubscribe;
  }, [subscribe, unsubscribe]);
  const marks = useMemo<Mark[]>(() => {
    const cpu = debugSnapshotRaw === null ? undefined : parseDebugSnapshot(debugSnapshotRaw)?.cpu;
    if (!cpu) return [];
    const sp = cpu.registers.find(r => /^(sp|r13)$/i.test(r.name))?.value;
    return [
      { name: "pc", address: cpu.pc_byte_addr },
      ...(sp === undefined ? [] : [{ name: "sp", address: board === "arduino-uno" ? sp + AVR_DATA : sp }]),
    ];
  }, [board, debugSnapshotRaw]);
  const uses = useMemo(() => (BOARD_MEMORY[nativeBoard(board)?.inventory.profile ?? board] ?? []).map(region => regionUse(region, parts ?? [])), [board, parts]);
  const holds = ({ region, used }: RegionUse) => used > 0 || marks.some(m => offsetIn(region, m.address) !== null);
  const main = new Set(uses.filter(use => use.region.flash || use.region.name === "SRAM"));
  const shown = uses.filter(use => main.has(use) || holds(use));
  const rest = uses.filter(use => !shown.includes(use));
  return <section className="memory-map" aria-label="Memory map">
    {parts === null || parts.length === 0
      ? <p className="debug-drawer-empty">Load an ELF file to see what it puts where.</p> : null}
    <div className="memory-columns">
      {shown.map(use => <Column key={use.region.base} use={use} marks={marks} avr={board === "arduino-uno"} />)}
    </div>
    {rest.length > 0 && <p className="memory-rest">Not used: {rest.map(({ region }) => `${region.name} ${formatSize(region.size)}`).join(", ")}</p>}
  </section>;
}

function Column({ use: { region, used, blocks }, marks, avr }: { use: RegionUse; marks: Mark[]; avr: boolean }) {
  const heights = blockHeights(blocks, HEIGHT);
  const total = heights.reduce((a, b) => a + b);
  const address = (value: number) => hex(avr && !region.flash ? value - AVR_DATA : value);
  const placed = marks.flatMap(mark => {
    const offset = offsetIn(region, mark.address);
    if (offset === null) return [];
    const at = region.base + offset;
    const index = blocks.findIndex(b => at >= b.start && at < b.start + b.size);
    const below = heights.slice(0, index).reduce((a, b) => a + b, 0);
    return [{ ...mark, bottom: below + heights[index] * (at - blocks[index].start) / blocks[index].size }];
  });
  return <figure className="memory-column">
    <figcaption>{region.name} <small>{formatSize(used)} of {formatSize(region.size)} used</small></figcaption>
    <div className="memory-body" style={{ height: total }}>
      <div className="memory-scale" aria-hidden="true">
        {blocks.filter(b => b.kind !== "free").map(b => <i key={b.start} style={{
          bottom: `${100 * (b.start - region.base) / region.size}%`, height: `max(2px, ${100 * b.size / region.size}%)`,
        }} />)}
      </div>
      <ol className="memory-blocks" reversed>
        {blocks.map((block, i) => <li key={block.start} data-kind={block.kind} style={{ height: heights[i] }}>
          <b>{labels[block.kind]}</b> <span>{formatSize(block.size)}</span>
          <code>{address(block.start)}</code>
        </li>).reverse()}
      </ol>
      {placed.map(mark => <div key={mark.name} className="memory-mark" style={{ bottom: mark.bottom }}
        title={`${mark.name} ${address(mark.address)}`}>{mark.name}</div>)}
    </div>
  </figure>;
}
