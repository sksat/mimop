import { expect, it, vi } from "vitest";
import type { NetworkPlan } from "../samples";
import { createNetworkSessions } from "./network";
import { blocked } from "./transport";

vi.mock("../worker/emulator.worker?worker", () => ({ default: class {} }));

const plan = { boards: [{ id: "a" }, { id: "b" }], wires: [], cables: [] } as unknown as NetworkPlan;

function setup() {
  const workers: { postMessage: ReturnType<typeof vi.fn>; terminate: ReturnType<typeof vi.fn>; onmessage?: (event: { data: unknown }) => void }[] = [];
  const sessions = createNetworkSessions(plan, () => {
    const worker = { postMessage: vi.fn(), terminate: vi.fn() };
    workers.push(worker);
    return worker as unknown as Worker;
  });
  return { workers, sessions };
}

it("shares one worker and gives each board its own events", () => {
  const { workers, sessions } = setup();
  const boards = [0, 1].map(index => {
    const transport = sessions(index), events = vi.fn();
    transport.subscribe(events, () => {});
    return { transport, events };
  });
  expect(workers).toHaveLength(1);
  const [worker] = workers;
  worker.onmessage!({ data: { type: "ready", epoch: 0 } });
  expect(worker.postMessage).toHaveBeenCalledWith({ type: "open_network", network: plan });
  for (const { events } of boards) expect(events).toHaveBeenCalledWith({ type: "ready", epoch: 0 });
  worker.onmessage!({ data: { member: 1, event: { type: "loaded", epoch: 1 } } });
  expect(boards[0].events).toHaveBeenCalledTimes(1);
  expect(boards[1].events).toHaveBeenLastCalledWith({ type: "loaded", epoch: 1 });
  boards[1].transport.send({ type: "run" });
  expect(worker.postMessage).toHaveBeenLastCalledWith({ member: 1, command: { type: "run" } });
  boards[0].transport.close();
  expect(worker.terminate).not.toHaveBeenCalled();
  boards[1].transport.close();
  expect(worker.terminate).toHaveBeenCalled();
});

it("ends all sessions when the emulator cannot be loaded, and says what is not available", () => {
  const { workers, sessions } = setup();
  const transports = [sessions(0), sessions(1)];
  expect(blocked(transports[0].status, "scenarios")).toBe("Not available with several boards yet.");
  workers[0].onmessage!({ data: { type: "load_failed", message: "offline" } });
  for (const { status } of transports) expect(status.connection).toEqual({ state: "closed", reason: "Could not load the emulator: offline" });
});
