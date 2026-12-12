import { useEffect, useRef, useState } from "react";
import type { SharedState } from "../share/link";
import type { BootSession } from "./useBootSettings";
import type { useEmulatorWorker } from "./useEmulatorWorker";

type EmulatorBoot = Pick<ReturnType<typeof useEmulatorWorker>, "wasmReady" | "bootConfigReady" | "bootConfig" | "setMmioPolicy" | "setBootRom" | "clearBootRom">;

/** Apply the settings carried by a v3 link before its firmware or state is opened. */
export function useSharedBootGate(incoming: SharedState | undefined, emu: EmulatorBoot, session: BootSession) {
  const [direct, setDirect] = useState(false);
  const command = useRef<"mmio" | "rom" | null>(null);
  const applied = useRef(false);
  const requiredRom = incoming?.v === 3 && incoming.boot === "rom" ? incoming.rom : undefined;
  const romMissing = !!requiredRom && !direct && emu.bootConfig.bootRom?.sha256 !== requiredRom;

  useEffect(() => {
    if (incoming?.v !== 3 || !emu.wasmReady || !emu.bootConfigReady || applied.current) return;
    if (incoming.mmio && incoming.mmio !== emu.bootConfig.mmio) {
      if (command.current !== "mmio") { command.current = "mmio"; emu.setMmioPolicy(incoming.mmio); }
      return;
    }
    const matching = session.rom;
    if (!direct && requiredRom && matching?.info.sha256 === requiredRom && emu.bootConfig.bootRom?.sha256 !== requiredRom) {
      if (command.current !== "rom") { command.current = "rom"; emu.setBootRom(matching.bytes); }
      return;
    }
    command.current = null;
    if (!romMissing && (!direct || emu.bootConfig.bootRom === null)) applied.current = true;
  }, [incoming, emu, session.rom, direct, requiredRom, romMissing]);

  const ready = !incoming || incoming.v !== 3 || (emu.bootConfigReady && (
    ((!incoming.mmio || emu.bootConfig.mmio === incoming.mmio) && !romMissing && (!direct || emu.bootConfig.bootRom === null))));
  return {
    incomingToApply: ready ? incoming : undefined,
    romMissing,
    requiredRom,
    bootDirect: () => { setDirect(true); emu.clearBootRom(); },
  };
}
