import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { EmulatorBridge } from "../../bindings/pkg-node/mimop_wasm";
import type { NetworkPlan } from "../samples";
import { createNetworkHandler, type NetworkBridgeLike } from "./network";
import type { WorkerCommand, WorkerEvent } from "./protocol";

/** An STM32F411 program that loops at its first instruction. */
function idle() {
  const bytes = new Uint8Array(512);
  bytes.set([127, 69, 76, 70, 1, 1, 1]);
  const view = new DataView(bytes.buffer);
  const flash = 0x08000000;
  [2, 40].forEach((value, i) => view.setUint16(16 + i * 2, value, true));
  [1, flash + 9, 52].forEach((value, i) => view.setUint32(20 + i * 4, value, true));
  [52, 32, 1, 40].forEach((value, i) => view.setUint16(40 + i * 2, value, true));
  [1, 84, flash, flash, 256, 256, 5, 4, 0x20005000, flash + 9, 0xe7fe].forEach((value, i) => view.setUint32(52 + i * 4, value, true));
  return bytes;
}

const board = (id: string) => ({
  id, board: "nucleo-f411re" as const, file: `${id}.elf`, view: null, components: [], at: {}, fixedSysClock: false, usbPeer: null,
});
const plan: NetworkPlan = {
  boards: [board("a"), board("b")],
  wires: [[["a", "PA0"], ["b", "PA1"]]],
  cables: [{ boards: ["a", "b"], latency: 5, jitter: 2, seed: "18446744073709551615" }],
};

function setup() {
  const events: { member: number; event: WorkerEvent }[] = [];
  const networks: { [name in keyof NetworkBridgeLike]: ReturnType<typeof vi.fn> }[] = [];
  const conflicts: string[][] = [];
  const handle = createNetworkHandler(plan, (member, event) => events.push({ member, event }),
    kind => new EmulatorBridge(kind),
    () => {
      const network = {
        add: vi.fn(), connect: vi.fn(), connect_ethernet: vi.fn(), run: vi.fn(), step: vi.fn(), time: vi.fn(() => 0),
        drive_gpio: vi.fn(() => true), drain_ethernet_frames: vi.fn(() => new Uint8Array()),
        take_conflicts: vi.fn(() => conflicts.shift() ?? []), free: vi.fn(),
      };
      networks.push(network);
      return network as unknown as NetworkBridgeLike;
    });
  const both = (command: WorkerCommand) => plan.boards.forEach((_, index) => handle(index, command));
  const of = (type: WorkerEvent["type"]) => events.filter(({ event }) => event.type === type);
  return { handle, both, of, networks, conflicts };
}

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it("connects the boards once all have firmware, and runs and pauses them together", () => {
  const { handle, both, networks } = setup();
  both({ type: "init", board: "nucleo-f411re" });
  handle(0, { type: "load_elf", data: idle() });
  handle(0, { type: "run" });
  expect(networks).toHaveLength(0);
  handle(1, { type: "load_elf", data: idle() });
  handle(1, { type: "run" });
  const [network] = networks;
  expect(network.add.mock.calls.map(([id]) => id)).toEqual(["a", "b"]);
  expect(network.connect.mock.calls).toEqual([[["a", "PA0", "b", "PA1"]]]);
  expect(network.connect_ethernet.mock.calls).toEqual([[["a", "b"], 5, 2, 2n ** 64n - 1n]]);
  expect(network.run).toHaveBeenCalledTimes(1);
  handle(0, { type: "pause" });
  vi.advanceTimersByTime(100);
  expect(network.run).toHaveBeenCalledTimes(1);
});

it("steps every board once", () => {
  const { handle, both, of, networks } = setup();
  both({ type: "init", board: "nucleo-f411re" });
  both({ type: "load_elf", data: idle() });
  const before = of("step_done").length;
  handle(0, { type: "step" });
  expect(networks[0].step).toHaveBeenCalledTimes(1);
  expect(of("step_done").slice(before).map(({ member }) => member)).toEqual([0, 1]);
});

it("connects again after a reset and keeps what the user drives", () => {
  const { handle, both, networks } = setup();
  both({ type: "init", board: "nucleo-f411re" });
  both({ type: "load_elf", data: idle() });
  handle(0, { type: "step" });
  handle(1, { type: "board_input", action: { kind: "gpio", pin: 1, level: "high" } });
  expect(networks[0].drive_gpio).toHaveBeenLastCalledWith(1, 1, 1);
  handle(0, { type: "reset" });
  expect(networks[0].free).toHaveBeenCalled();
  handle(0, { type: "step" });
  expect(networks[1].drive_gpio.mock.calls).toEqual([[1, 1, 1]]);
});

it("reports a wire that two outputs drive, once", () => {
  const { handle, both, of, conflicts } = setup();
  both({ type: "init", board: "nucleo-f411re" });
  both({ type: "load_elf", data: idle() });
  conflicts.push(["a.PA0"], ["a.PA0"]);
  handle(0, { type: "step" });
  handle(0, { type: "step" });
  expect(of("warning").map(({ member, event }) => [member, "message" in event && event.message])).toEqual(
    [0, 1].map(member => [member, "Two outputs drive a wire to different levels: a.PA0"]));
});
