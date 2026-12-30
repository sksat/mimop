import type { SpeedTarget } from "../session/protocol";
import { useCallback, useState } from "react";
import type { Board } from "../wasm";
import type { BootConfig, MmioPolicy, RomInfo } from "../boot/bootConfig";

/** Bytes remain in App memory so a board switch can create a new worker. */
export function useBootSettings(board?: Board) {
  const [wiring, setWiring] = useState<{ board?: Board; devices: string[] }>({ board, devices: [] });
  if (wiring.board !== board) setWiring({ board, devices: [] });
  const [speed, setSpeed] = useState<SpeedTarget>(1);
  const [mmio, setMmio] = useState<MmioPolicy>("strict");
  const [rom, setRom] = useState<{ bytes: Uint8Array; info: RomInfo } | null>(null);
  const apply = useCallback((config: BootConfig, bytes?: Uint8Array | null) => {
    setMmio(config.mmio);
    setWiring({ board, devices: config.devices });
    // A worker-acknowledged config without a ROM (clear, or a restored
    // DirectElf state) must not leave bytes to replay after a board switch.
    if (bytes === null || config.bootRom === null) setRom(null);
    else if (bytes && config.bootRom) setRom({ bytes, info: config.bootRom });
  }, [board]);
  return { speed, setSpeed, mmio, rom, devices: wiring.devices, apply };
}
export type BootSession = ReturnType<typeof useBootSettings>;
