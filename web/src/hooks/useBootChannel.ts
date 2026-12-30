import { useCallback, useRef, useState } from "react";
import { boardSoc, type BootConfig, type LiveBoot, type MmioPolicy } from "../boot/bootConfig";
import type { BusComponentInfo } from "../connected/busComponents";
import type { Board } from "../wasm";
import type { SessionCommand, EventPayload } from "../session/protocol";
import type { BootSession } from "./useBootSettings";

type BootEvent = Extract<EventPayload, { type: "boot_config" }>;

/** Worker boot settings, including the initial session replay and command acknowledgments. */
export function useBootChannel(send: (command: SessionCommand) => void, session: React.RefObject<BootSession | undefined>) {
  const [bootConfig, setBootConfig] = useState<BootConfig>({ mmio: "strict", bootRom: null, components: [] });
  const [bus, setBus] = useState<{ supported: boolean; componentStatus: BusComponentInfo[] }>({ supported: false, componentStatus: [] });
  // Keeps the rejected list with its message so a later request for other
  // components can tell a fresh rejection from a stale one.
  const [componentError, setComponentError] = useState<{ message: string; specs: string[] } | null>(null);
  // Pairs a request with its canonical form; later config events (the reload
  // that follows the change, a restore) must not erase what was asked for.
  const [acceptedComponentSpecs, setAcceptedComponentSpecs] = useState<{ requested: string[]; canonical: string[] } | null>(null);
  const [bootConfigReady, setBootConfigReady] = useState(false);
  const [bootSettingBusy, setBootSettingBusy] = useState(false);
  const [liveBoot, setLiveBoot] = useState<LiveBoot>({ mode: "direct", mmio: "strict" });
  const [mmioWarnings, setMmioWarnings] = useState<string[]>([]);
  const [bootNotice, setBootNotice] = useState<string | null>(null);
  const awaitingInitial = useRef(true);
  const replayRemaining = useRef(0);
  const pendingBytes = useRef<Uint8Array | null | undefined>(undefined);
  const pendingChange = useRef<SessionCommand | null>(null);
  const pendingForRestore = useRef(false);
  const syncRestored = useRef(false);
  // The worker refuses settings that arrive before its init command.
  const queued = useRef<SessionCommand | null>(null);

  const clearReady = useCallback(() => setBootConfigReady(false), []);
  const clearWarnings = useCallback(() => setMmioWarnings([]), []);

  const init = (board: Board) => {
    awaitingInitial.current = true;
    setBootConfigReady(false);
    setComponentError(null);
    const saved = session.current;
    replayRemaining.current = (saved?.mmio === "lenient" ? 1 : 0) + (saved?.rom?.info.soc === boardSoc(board) ? 1 : 0);
    if (saved?.components.length) {
      replayRemaining.current++;
      send({ type: "set_components", specs: saved.components });
    }
    if (saved?.mmio === "lenient") send({ type: "set_mmio_policy", policy: "lenient" });
    if (saved?.rom) {
      if (saved.rom.info.soc === boardSoc(board)) send({ type: "set_boot_rom", data: saved.rom.bytes });
      else setBootNotice("The selected boot ROM was not applied to this board.");
    }
  };

  const sendQueued = () => {
    const command = queued.current;
    queued.current = null;
    if (command) send(command);
    return !!command;
  };

  /** Returns true if the acknowledged change requires a firmware reload. */
  const acceptConfig = (event: BootEvent, firmwareLoaded: boolean): boolean => {
    const initial = awaitingInitial.current;
    awaitingInitial.current = false;
    if (!initial && replayRemaining.current > 0) replayRemaining.current -= 1;
    if (replayRemaining.current === 0) setBootConfigReady(true);
    setBootConfig(event.config);
    setLiveBoot({ ...event.live, components: event.config.components });
    // The bridge may expand default addresses or normalize pin names from a link.
    if (pendingChange.current?.type === "set_components") setAcceptedComponentSpecs({ requested: pendingChange.current.specs, canonical: event.config.components });
    setComponentError(null);
    let reload = false;
    if (replayRemaining.current === 0 && sendQueued()) return false;
    if (pendingChange.current && !initial && replayRemaining.current === 0) {
      if (pendingChange.current.type === "set_components") setBus(previous => ({ ...previous, componentStatus: [] }));
      pendingChange.current = null;
      setBootSettingBusy(false);
      if (pendingBytes.current !== undefined) setBootNotice(null);
      session.current?.apply(event.config, pendingBytes.current);
      pendingBytes.current = undefined;
      // A ROM picked for a pending restore must not reset the paused
      // session: the restore may still be refused.
      reload = firmwareLoaded && !pendingForRestore.current;
    }
    if (syncRestored.current) {
      syncRestored.current = false;
      session.current?.apply(event.config);
    }
    return reload;
  };

  const acceptError = (message?: string) => {
    if (pendingChange.current?.type === "set_components" && message) setComponentError({ message, specs: pendingChange.current.specs });
    if (replayRemaining.current > 0 && (!pendingChange.current || queued.current)) {
      replayRemaining.current -= 1;
      if (replayRemaining.current > 0) return;
      setBootConfigReady(true);
      if (!awaitingInitial.current && sendQueued()) return;
    }
    if (pendingChange.current) {
      queued.current = null;
      pendingChange.current = null;
      setBootSettingBusy(false);
      pendingBytes.current = undefined;
    }
  };

  const change = useCallback((command: SessionCommand, bytes: Uint8Array | null | undefined, allowed: boolean) => {
    if (!allowed || pendingChange.current) return false;
    pendingChange.current = command;
    if (command.type === "set_components") setComponentError(null);
    pendingForRestore.current = command.type === "set_boot_rom" && !!command.forRestore;
    setBootSettingBusy(true);
    pendingBytes.current = bytes;
    if (awaitingInitial.current || replayRemaining.current > 0) queued.current = command;
    else send(command);
    return true;
  }, [send]);

  return { bootConfig, bootConfigReady, bootSettingBusy, liveBoot, mmioWarnings, bootNotice,
    busComponents: { ...bus, error: componentError?.message ?? null, errorFor: componentError?.specs ?? null }, acceptedComponentSpecs,
    acceptBusComponents: ({ supported, componentStatus }: Extract<EventPayload, { type: "bus_components" }>) => setBus({ supported, componentStatus }),
    join(snapshot: import("../session/transport").ConnectSnapshot) {
      awaitingInitial.current = false;
      replayRemaining.current = 0;
      queued.current = pendingChange.current = null;
      pendingBytes.current = undefined;
      syncRestored.current = false;
      setAcceptedComponentSpecs(null);
      setBootSettingBusy(false);
      setBootNotice(null);
      clearWarnings();
      acceptConfig({ ...snapshot, type: "boot_config" }, false);
      setBus({ supported: snapshot.supported, componentStatus: snapshot.componentStatus });
    },
    init, acceptConfig, acceptError, change,
    expectsReplayAck: () => awaitingInitial.current || replayRemaining.current > 0,
    clearReady,
    clearWarnings,
    restoreAcknowledged: () => { syncRestored.current = true; setMmioWarnings([]); },
    acceptWarnings: (event: Extract<EventPayload, { type: "mmio_warnings" }>) => setMmioWarnings((previous) => event.start === 0 ? event.warnings : [...previous, ...event.warnings]),
    setMmioPolicy: (policy: MmioPolicy, allowed: boolean) => change({ type: "set_mmio_policy", policy }, undefined, allowed),
    setBootRom: (data: Uint8Array, allowed: boolean) => change({ type: "set_boot_rom", data }, data, allowed),
    setBootRomForRestore: (data: Uint8Array, allowed: boolean) => change({ type: "set_boot_rom", data, forRestore: true }, data, allowed),
    clearBootRom: (allowed: boolean) => change({ type: "clear_boot_rom" }, null, allowed),
  };
}
