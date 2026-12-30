import { useEffect, useRef, useState } from "react";
import type { SharedState } from "../share/link";
import type { BootSession } from "./useBootSettings";
import type { useEmulatorWorker } from "./useEmulatorWorker";

type EmulatorBoot = Pick<ReturnType<typeof useEmulatorWorker>, "wasmReady" | "bootConfigReady" | "bootConfig" | "acceptedComponentSpecs" | "busComponents" | "setComponents" | "setMmioPolicy" | "setBootRom" | "clearBootRom">;

/**
 * Bring the session to the settings a firmware link was made with before it
 * is opened. A link without settings (v1, or a v3 field left out) means the
 * defaults, so a tab's earlier Lenient or ROM selection must not leak into
 * it. State links (v2) carry their own settings in the state. Once opened,
 * later changes by the user do not close the gate again.
 */
export function useSharedBootGate(incoming: SharedState | undefined, emu: EmulatorBoot, session: BootSession) {
  const [direct, setDirect] = useState(false);
  const [openedFor, setOpenedFor] = useState<SharedState | undefined>(undefined);
  const sent = useRef<string | null>(null);
  const governed = !!incoming && incoming.v !== 2;
  const open = !governed || openedFor === incoming;
  const requiredRom = incoming?.v === 3 && incoming.boot === "rom" ? incoming.rom : undefined;
  const targetMmio = incoming?.v === 3 ? incoming.mmio ?? "strict" : "strict";
  const targetRom = requiredRom && !direct ? requiredRom : null;
  const { bootConfig } = emu;
  const targetComponents = incoming?.v === 3 ? incoming.components : undefined;
  const [componentFailure, setComponentFailure] = useState<{ link: SharedState; message: string } | null>(null);
  const componentsRejected = componentFailure && componentFailure.link === incoming ? componentFailure.message : null;
  const same = (specs: string[]) => specs.length === (targetComponents?.length ?? 0) && specs.every((spec, i) => spec === targetComponents?.[i]);
  const accepted = emu.acceptedComponentSpecs;
  // A rejected list opens the link without components instead of gating it
  // forever. The bridge keeps the old wiring on rejection, so it is cleared first.
  const componentsMatch = componentsRejected !== null ? bootConfig.components.length === 0 : same(bootConfig.components) ||
    (!!accepted && same(accepted.requested) && accepted.canonical.every((spec, i) => spec === bootConfig.components[i]) && accepted.canonical.length === bootConfig.components.length);
  const componentError = emu.busComponents.error;
  // Only an error for this very list is the link's rejection; one left over
  // from the user's own panel input must not stop the gate from trying.
  const rejectedHere = !!emu.busComponents.errorFor && same(emu.busComponents.errorFor);
  if (!open && incoming && targetComponents?.length && componentError && rejectedHere && !componentsRejected) {
    setComponentFailure({ link: incoming, message: componentError });
  }
  if (!open && emu.wasmReady && emu.bootConfigReady && componentsMatch && bootConfig.mmio === targetMmio && (bootConfig.bootRom?.sha256 ?? null) === targetRom) {
    setOpenedFor(incoming);
  }

  useEffect(() => {
    if (open || !emu.wasmReady || !emu.bootConfigReady) return;
    const send = (key: string, command: () => void) => {
      if (sent.current !== key) { sent.current = key; command(); }
    };
    if (bootConfig.mmio !== targetMmio) return send(`mmio:${targetMmio}`, () => emu.setMmioPolicy(targetMmio));
    if (!componentsMatch && componentsRejected !== null) return send("components:rejected", () => emu.setComponents([]));
    if (!componentsMatch) return send(`components:${JSON.stringify(targetComponents)}`, () => emu.setComponents(targetComponents ?? []));
    if (targetRom === null && bootConfig.bootRom !== null) return send("direct", () => emu.clearBootRom());
    const rom = session.rom;
    if (targetRom !== null && rom?.info.sha256 === targetRom) send(`rom:${targetRom}`, () => emu.setBootRom(rom.bytes));
  }, [open, emu, bootConfig, session.rom, targetMmio, targetRom, componentsMatch, componentsRejected, targetComponents]);

  return {
    incomingToApply: open ? incoming : undefined,
    romMissing: !open && !!targetRom && emu.bootConfig.bootRom?.sha256 !== targetRom,
    requiredRom,
    mismatch: !open && !!targetRom && !!session.rom && session.rom.info.sha256 !== targetRom ? session.rom.info.sha256 : null,
    bootDirect: () => setDirect(true),
    componentsRejected,
  };
}
