import type { NetworkPlan } from "../samples";
import { createHandler, type EmulatorBridgeLike } from "./emulator.worker";
import type { WorkerCommand, WorkerEvent } from "./protocol";
import { createMessageChannelScheduler } from "./scheduler";
import { Pacer } from "./speed-control";
import type { SpeedTarget } from "../session/protocol";

export interface NetworkBridgeLike {
  add(id: string, board: EmulatorBridgeLike): void;
  connect(pins: string[]): void;
  connect_ethernet(boards: string[], latencyNs: number, jitterNs: number, seed: bigint): void;
  run(ns: number): void;
  step(): void;
  time(): number;
  drive_gpio(board: number, pin: number, level: number): boolean;
  drain_ethernet_frames(board: number): Uint8Array;
  take_conflicts(): string[];
  free(): void;
}

const NS_PER_S = 1e9;
/** One slice. The RTT buffer of a board is read after each. */
const FIRST_SLICE_NS = 1e6, LAST_SLICE_NS = 4e6;
/** How long a slice may keep the worker from reading its messages. */
const SLICE_MS = 8;

/** Runs the boards of a project together. Each keeps its own handler for all but the run loop. */
export function createNetworkHandler(
  plan: NetworkPlan,
  emit: (member: number, event: WorkerEvent, transfer: Transferable[] | undefined, epoch: number) => void,
  createEmulator: (board: string) => EmulatorBridgeLike,
  createNetwork: () => NetworkBridgeLike,
) {
  /** Levels that the user applies to pins, by board. The wire of a pin takes them over. */
  const driven = plan.boards.map(() => new Map<number, number>());
  /** Undefined after a board started again, until the next use. */
  let network: NetworkBridgeLike | undefined;
  let conflict = "";
  let targetSpeed: SpeedTarget = 1;
  let sliceNs = FIRST_SLICE_NS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const pacer = new Pacer();
  const soon = createMessageChannelScheduler();

  const handlers = plan.boards.map((_, index) => createHandler(
    (event, transfer, epoch) => emit(index, event, transfer, epoch),
    kind => {
      const board = createEmulator(kind);
      const load = board.load_elf, drive = board.drive_gpio, frames = board.drain_ethernet_frames;
      // The bridge has these as methods of its class. The network carries out what reaches a wire.
      board.load_elf = data => {
        disconnect();
        driven[index].clear();
        load.call(board, data);
      };
      board.drive_gpio = (pin, level) => {
        driven[index].set(pin, level);
        if (!network?.drive_gpio(index, pin, level)) drive.call(board, pin, level);
      };
      board.drain_ethernet_frames = () => network?.drain_ethernet_frames(index) ?? frames!.call(board);
      return board;
    }));
  const members = handlers.map(handler => handler.member);

  function disconnect() {
    network?.free();
    network = undefined;
  }

  function connected() {
    if (network) return network;
    const next = createNetwork();
    try {
      plan.boards.forEach(({ id }, index) => next.add(id, members[index].bridge!));
      for (const wire of plan.wires) next.connect(wire.flat());
      for (const { boards, latency, jitter, seed } of plan.cables) next.connect_ethernet(boards, latency, jitter, BigInt(seed));
      driven.forEach((pins, index) => pins.forEach((level, pin) => next.drive_gpio(index, pin, level)));
    } catch (error) {
      next.free();
      throw error;
    }
    return network = next;
  }

  function warn(message: string) {
    handlers.forEach((_, index) => emit(index, { type: "warning", epoch: 0, message }, undefined, Infinity));
  }

  function checkWires() {
    const found = network!.take_conflicts()[0];
    if (!found || found === conflict) return;
    conflict = found;
    warn(`Two outputs drive a wire to different levels: ${found}`);
  }

  function stop() {
    clearTimeout(timer);
    soon.cancel();
    pacer.reset();
    for (const member of members) member.pause();
  }

  function iterate() {
    for (const member of members) member.prepareSlice();
    const before = performance.now();
    const ns = sliceNs;
    try {
      network!.run(ns);
      checkWires();
    } catch {
      // The state of the board that halted has the reason.
    }
    members.forEach(member => member.bridge?.poll_rtt());
    const progress = members.map(member => member.finishSlice());
    if (progress.includes(undefined)) return stop();
    const after = performance.now();
    const next = pacer.next(before, after, { ticksExecuted: ns, sysClkHz: NS_PER_S, targetSpeed, currentBatchSize: ns });
    sliceNs = Math.round(Math.max(1000, Math.min(next.batchSize, LAST_SLICE_NS, ns * SLICE_MS / Math.max(0.1, after - before))));
    if (next.sleepMs > 0) timer = setTimeout(iterate, next.sleepMs);
    else soon.schedule(iterate);
  }

  return function handle(index: number, command: WorkerCommand) {
    const running = members.some(member => member.running);
    switch (command.type) {
      case "run":
      case "step":
        if (running || !members.every(member => member.loaded)) return;
        try {
          connected();
        } catch (error) {
          return warn(String(error));
        }
        if (command.type === "run") {
          sliceNs = FIRST_SLICE_NS;
          for (const member of members) member.start();
          return iterate();
        }
        // The first one steps all boards, and the others show what happened.
        members.forEach((member, i) => member.step(i ? () => {} : () => {
          try {
            network!.step();
            checkWires();
          } catch {
            // As above.
          }
        }));
        return;
      case "pause":
        return stop();
      case "load_elf":
      case "reset":
        if (running) stop();
        break;
      case "set_speed":
        targetSpeed = command.target;
        pacer.reset();
        handlers.forEach(handler => handler(command));
        return;
    }
    handlers[index](command);
  };
}
