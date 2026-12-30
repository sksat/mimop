import EmulatorWorker from "../worker/emulator.worker?worker";
import { wasmModule } from "../wasmModule";
import { workerAccess, type SessionEvent, type Transport } from "./transport";

export function createWorkerTransport(): Transport {
  const worker = new EmulatorWorker();
  let status = workerAccess;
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
    try {
      for (const listener of listeners) listener(data);
    } finally {
      if (data.type === "frame" && status.connection.state === "open") {
        worker.postMessage({ type: "frame_return", buffer: data.buffer }, [data.buffer]);
      }
    }
  };
  return {
    get status() { return status; },
    send(command) {
      if (status.connection.state === "open") worker.postMessage(command);
    },
    subscribe(listener, change) {
      listeners.add(listener);
      changes.add(change);
      return () => { listeners.delete(listener); changes.delete(change); };
    },
    close: () => close("Emulator worker stopped."),
  };
}
