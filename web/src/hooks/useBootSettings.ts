import type { SpeedTarget } from "../session/protocol";
import { useCallback, useState } from "react";
import type { Board } from "../wasm";
import type { BootConfig, MmioPolicy, RomInfo } from "../boot/bootConfig";

/** Bytes remain in App memory so a board switch can create a new worker. */
export function useBootSettings(board?: Board, initial?: {speed:SpeedTarget; mmio:MmioPolicy; rom:{bytes:Uint8Array;info:RomInfo}|null}) {
  const [wiring, setWiring] = useState<{ board?: Board; components: string[] }>({ board, components: [] });
  if (wiring.board !== board) setWiring({ board, components: [] });
  const [speed, setSpeed] = useState<SpeedTarget>(initial?.speed ?? 1);
  const [mmio, setMmio] = useState<MmioPolicy>(initial?.mmio ?? "strict");
  const [rom, setRom] = useState<{ bytes: Uint8Array; info: RomInfo } | null>(initial?.rom ?? null);
  const apply = useCallback((config: BootConfig, bytes?: Uint8Array | null) => {
    setMmio(config.mmio);
    setWiring({ board, components: config.components });
    // A worker-acknowledged config without a ROM (clear, or a restored
    // DirectElf state) must not leave bytes to replay after a board switch.
    if (bytes === null || config.bootRom === null) setRom(null);
    else if (bytes && config.bootRom) setRom({ bytes, info: config.bootRom });
  }, [board]);
  return { speed, setSpeed, mmio, rom, components: wiring.components, apply };
}
export type BootSession = ReturnType<typeof useBootSettings>;
