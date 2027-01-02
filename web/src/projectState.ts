import type { Sample } from "./samples";

export interface OpenedProject {
  project: Pick<Sample, "boards" | "title" | "file" | "components" | "at" | "seed" | "peer" | "fixedSysClock" | "network">;
  sample?: Sample;
  bytes: Uint8Array;
  /** The firmware of each board of a network. */
  parts?: Uint8Array[];
  draft?: string;
  run?: boolean;
}

interface Contents {
  board: string;
  bytes?: Uint8Array;
  components: string[];
  moves: string;
  draft: string;
  seed: string;
}

export function changed(saved: Contents, current: Contents, untitled: boolean) {
  const { board, bytes, components, moves, draft, seed } = current;
  if (untitled && !components.length && !moves && !draft) return false;
  return board !== saved.board || draft !== saved.draft || seed !== saved.seed ||
    moves !== saved.moves || JSON.stringify(components) !== JSON.stringify(saved.components) ||
    (bytes !== saved.bytes && (bytes?.length !== saved.bytes?.length ||
      !!bytes?.some((value, i)=>value !== saved.bytes?.[i])));
}
