import EmulatorWorker from "../worker/emulator.worker?worker";
import type { LoadFailed, ProjectRead } from "../worker/protocol";
import { createProjectReader } from "./projectReader";
import type { SessionCommand } from "./protocol";
import { workerAccess, type SessionEvent, type Transport } from "./transport";

const reader = createProjectReader(() => createWorkerTransport().close);
export const readProjectFile = reader.read;

export function createWorkerTransport(): Transport {
  const worker = new EmulatorWorker();
  let status = workerAccess;
  // The worker's first message says that it is ready.
  let held: SessionCommand[] | undefined = [];
  const listeners = new Set<(event: SessionEvent) => void>();
  const changes = new Set<(status: Transport["status"]) => void>();
  function close(reason: string, failed = true) {
    if (status.connection.state === "closed") return;
    status = { ...status, connection: { state: "closed", reason } };
    worker.terminate();
    for (const change of changes) change(status);
    listeners.clear();
    changes.clear();
    reader.gone(worker, failed ? reason : undefined);
  }
  reader.starting(worker);
  worker.onerror = event => close(event.message || "Emulator worker failed.");
  worker.onmessage = ({ data }: MessageEvent<SessionEvent | ProjectRead | LoadFailed>) => {
    if (data.type === "project_read") return reader.answer(data);
    if (data.type === "load_failed") return close(`Could not load the emulator: ${data.message}`);
    if (held) reader.ready(worker, request => worker.postMessage(request));
    const commands = held;
    held = undefined;
    try {
      for (const listener of listeners) listener(data);
    } finally {
      for (const command of commands ?? []) transport.send(command);
      if (data.type === "frame" && status.connection.state === "open") {
        worker.postMessage({ type: "frame_return", buffer: data.buffer }, [data.buffer]);
      }
    }
  };
  const transport: Transport = {
    get status() { return status; },
    send(command) {
      if (status.connection.state !== "open") return;
      if (held) held.push(command);
      else worker.postMessage(command);
    },
    subscribe(listener, change) {
      listeners.add(listener);
      changes.add(change);
      return () => { listeners.delete(listener); changes.delete(change); };
    },
    close: () => close("Emulator worker stopped.", false),
  };
  return transport;
}
