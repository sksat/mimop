import { beforeEach, expect, it, vi } from "vitest";
import { createWorkerTransport, readProjectFile } from "./worker";

const { workers } = vi.hoisted(() => ({
  workers: [] as {
    postMessage: ReturnType<typeof vi.fn>;
    terminate: ReturnType<typeof vi.fn>;
    onmessage?: (event: { data: unknown }) => void;
  }[],
}));
vi.mock("../worker/emulator.worker?worker", () => ({
  default: class {
    postMessage = vi.fn();
    terminate = vi.fn();
    constructor() { workers.push(this); }
  },
}));

beforeEach(() => { workers.length = 0; });

it("holds commands until the worker is ready", () => {
  const transport = createWorkerTransport();
  const [worker] = workers;
  const compile = { type: "scenario_compile", source: "", requestId: 1 } as const;
  const init = { type: "init", board: "pico" } as const;
  transport.subscribe(event => { if (event.type === "ready") transport.send(init); }, () => {});
  transport.send(compile);
  expect(worker.postMessage).not.toHaveBeenCalled();
  worker.onmessage!({ data: { type: "ready", epoch: 0 } });
  expect(worker.postMessage.mock.calls).toEqual([[init], [compile]]);
  transport.close();
});

it("closes with the reason when the emulator cannot be loaded", () => {
  const transport = createWorkerTransport();
  workers[0].onmessage!({ data: { type: "load_failed", message: "offline" } });
  expect(transport.status.connection).toEqual({
    state: "closed",
    reason: "Could not load the emulator: offline",
  });
  expect(workers[0].terminate).toHaveBeenCalled();
});

const ready = { data: { type: "ready", epoch: 0 } };
const asked = (worker: (typeof workers)[number]) => worker.postMessage.mock.lastCall?.[0];

it("has the emulator worker read a project", async () => {
  const transport = createWorkerTransport();
  const [worker] = workers;
  const good = readProjectFile("good");
  worker.onmessage!(ready);
  worker.onmessage!({ data: { type: "project_read", id: asked(worker).id, json: "{}" } });
  expect(await good).toBe("{}");
  const bad = readProjectFile("bad");
  worker.onmessage!({ data: { type: "project_read", id: asked(worker).id, error: "no board" } });
  await expect(bad).rejects.toThrow("no board");
  expect(workers).toHaveLength(1);
  transport.close();
});

it("asks the next worker when a session ends before the answer", async () => {
  const first = createWorkerTransport();
  const project = readProjectFile("text");
  first.close();
  const second = createWorkerTransport();
  workers[1].onmessage!(ready);
  expect(asked(workers[1])).toMatchObject({ type: "read_project", source: "text" });
  workers[1].onmessage!({ data: { type: "project_read", id: asked(workers[1]).id, json: "{}" } });
  expect(await project).toBe("{}");
  expect(workers).toHaveLength(2);
  second.close();
});

it("starts a worker when no session follows", async () => {
  const last = createWorkerTransport();
  const project = readProjectFile("text");
  last.close();
  await vi.waitFor(() => expect(workers).toHaveLength(2));
  workers[1].onmessage!(ready);
  workers[1].onmessage!({ data: { type: "project_read", id: asked(workers[1]).id, json: "{}" } });
  expect(await project).toBe("{}");
  expect(workers[1].terminate).toHaveBeenCalled();
});

it("fails a project when the emulator cannot be loaded", async () => {
  createWorkerTransport();
  const project = readProjectFile("text");
  workers[0].onmessage!({ data: { type: "load_failed", message: "offline" } });
  await expect(project).rejects.toThrow("offline");
});

it("starts a worker for the length of the read when the session is native", async () => {
  const project = readProjectFile("text");
  const [worker] = workers;
  worker.onmessage!(ready);
  worker.onmessage!({ data: { type: "project_read", id: asked(worker).id, json: "{}" } });
  await project;
  expect(worker.terminate).toHaveBeenCalled();
});
