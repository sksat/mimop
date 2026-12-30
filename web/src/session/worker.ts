import EmulatorWorker from "../worker/emulator.worker?worker";
import { wasmModule } from "../wasmModule";
import type { SessionCommand } from "./protocol";
import { workerAccess, type SessionEvent, type Transport } from "./transport";

export function createWorkerTransport(): Transport {
  const worker = new EmulatorWorker();
  let status = workerAccess;
  // The worker takes its first message as the module, and sends its own first one when it is ready.
  let held: SessionCommand[] | undefined = [];
  const listeners = new Set<(event: SessionEvent) => void>();
  const changes = new Set<(status: Transport["status"]) => void>();
  function close(reason: string) {
    if (status.connection.state === "closed") return;
    status = { ...status, connection: { state: "closed", reason } };
    worker.terminate();
    for (const change of changes) change(status);
    listeners.clear();
    changes.clear();
  }
  wasmModule().then(
    module => { if (status.connection.state === "open") worker.postMessage(module); },
    error => close(`Could not load the emulator: ${error instanceof Error ? error.message : error}`),
  );
  worker.onerror = event => close(event.message || "Emulator worker failed.");
  worker.onmessage = ({ data }: MessageEvent<SessionEvent>) => {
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
    close: () => close("Emulator worker stopped."),
  };
  return transport;
}
