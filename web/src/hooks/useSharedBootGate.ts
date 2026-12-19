import { useEffect, useRef, useState } from "react";
import type { SharedState } from "../share/link";
import type { BootSession } from "./useBootSettings";
import type { useEmulatorWorker } from "./useEmulatorWorker";

type EmulatorBoot = Pick<ReturnType<typeof useEmulatorWorker>, "wasmReady" | "bootConfigReady" | "bootConfig" | "acceptedDeviceSpecs" | "busDevices" | "setBusDevices" | "setMmioPolicy" | "setBootRom" | "clearBootRom">;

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
  const targetDevices = incoming?.v === 3 ? incoming.devices : undefined;
  const [deviceFailure, setDeviceFailure] = useState<{ link: SharedState; message: string } | null>(null);
  const devicesRejected = deviceFailure && deviceFailure.link === incoming ? deviceFailure.message : null;
  const same = (specs: string[]) => specs.length === (targetDevices?.length ?? 0) && specs.every((spec, i) => spec === targetDevices?.[i]);
  const accepted = emu.acceptedDeviceSpecs;
  // A rejected list opens the link without devices instead of gating it
  // forever. The bridge keeps the old wiring on rejection, so it is cleared first.
  const devicesMatch = devicesRejected !== null ? bootConfig.devices.length === 0 : same(bootConfig.devices) ||
    (!!accepted && same(accepted.requested) && accepted.canonical.every((spec, i) => spec === bootConfig.devices[i]) && accepted.canonical.length === bootConfig.devices.length);
  const deviceError = emu.busDevices.error;
  // Only an error for this very list is the link's rejection; one left over
  // from the user's own panel input must not stop the gate from trying.
  const rejectedHere = !!emu.busDevices.errorFor && same(emu.busDevices.errorFor);
  if (!open && incoming && targetDevices?.length && deviceError && rejectedHere && !devicesRejected) {
    setDeviceFailure({ link: incoming, message: deviceError });
  }
  if (!open && emu.wasmReady && emu.bootConfigReady && devicesMatch && bootConfig.mmio === targetMmio && (bootConfig.bootRom?.sha256 ?? null) === targetRom) {
    setOpenedFor(incoming);
  }

  useEffect(() => {
    if (open || !emu.wasmReady || !emu.bootConfigReady) return;
    const send = (key: string, command: () => void) => {
      if (sent.current !== key) { sent.current = key; command(); }
    };
    if (bootConfig.mmio !== targetMmio) return send(`mmio:${targetMmio}`, () => emu.setMmioPolicy(targetMmio));
    if (!devicesMatch && devicesRejected !== null) return send("devices:rejected", () => emu.setBusDevices([]));
    if (!devicesMatch) return send(`devices:${JSON.stringify(targetDevices)}`, () => emu.setBusDevices(targetDevices ?? []));
    if (targetRom === null && bootConfig.bootRom !== null) return send("direct", () => emu.clearBootRom());
    const rom = session.rom;
    if (targetRom !== null && rom?.info.sha256 === targetRom) send(`rom:${targetRom}`, () => emu.setBootRom(rom.bytes));
  }, [open, emu, bootConfig, session.rom, targetMmio, targetRom, devicesMatch, devicesRejected, targetDevices]);

  return {
    incomingToApply: open ? incoming : undefined,
    romMissing: !open && !!targetRom && emu.bootConfig.bootRom?.sha256 !== targetRom,
    requiredRom,
    mismatch: !open && !!targetRom && !!session.rom && session.rom.info.sha256 !== targetRom ? session.rom.info.sha256 : null,
    bootDirect: () => setDirect(true),
    devicesRejected,
  };
}
