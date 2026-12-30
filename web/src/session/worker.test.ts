import { beforeEach, expect, it, vi } from "vitest";
import { wasmModule } from "../wasmModule";
import { createWorkerTransport } from "./worker";

vi.mock("../wasmModule", () => ({ wasmModule: vi.fn() }));
const { workers } = vi.hoisted(() => ({
  workers: [] as { postMessage: ReturnType<typeof vi.fn>; terminate: ReturnType<typeof vi.fn> }[],
}));
vi.mock("../worker/emulator.worker?worker", () => ({
  default: class {
    postMessage = vi.fn();
    terminate = vi.fn();
    constructor() { workers.push(this); }
  },
}));

beforeEach(() => { workers.length = 0; });

it("hands the module that the page compiled to the worker", async () => {
  const module = {} as WebAssembly.Module;
  vi.mocked(wasmModule).mockResolvedValue(module);
  createWorkerTransport();
  await vi.waitFor(() => expect(workers[0].postMessage).toHaveBeenCalledWith(module));
});

it("closes with the reason when the emulator cannot be loaded", async () => {
  vi.mocked(wasmModule).mockRejectedValue(new Error("offline"));
  const transport = createWorkerTransport();
  await vi.waitFor(() => expect(transport.status.connection).toEqual({
    state: "closed",
    reason: "Could not load the emulator: offline",
  }));
  expect(workers[0].terminate).toHaveBeenCalled();
});
