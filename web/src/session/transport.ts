import type { EventPayload, SessionCommand } from "./protocol";

export type Connection = { state: "connecting" | "open" } | { state: "closed"; reason: string };
export interface Capabilities {
  firmware: boolean;
  wiring: boolean;
  boot: boolean;
  speed: boolean;
  scenarios: boolean;
  saveState: boolean;
  input: boolean;
}
export interface SessionStatus {
  connection: Connection;
  capabilities: Capabilities;
  role: "control" | "observe";
}
export const workerAccess: SessionStatus = {
  connection: { state: "open" },
  role: "control",
  capabilities: { firmware: true, wiring: true, boot: true, speed: true, scenarios: true, saveState: true, input: true },
};

// epoch is the session generation at emission, including for non-terminal events.
export type SessionEvent = EventPayload & { epoch: number };
export interface Transport {
  readonly status: SessionStatus;
  send(command: SessionCommand): void;
  // Frame bytes are borrowed for the duration of the callback.
  subscribe(event: (event: SessionEvent) => void, change: (status: SessionStatus) => void): () => void;
  close(): void;
}
