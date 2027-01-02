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
  /** Why the capabilities that are missing do. */
  reason?: string;
  busy?: boolean;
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
type Fields<T extends EventPayload["type"]> = Omit<Extract<EventPayload, { type: T }>, "type" | "epoch">;
export type DisplayFrame = Fields<"frame">;
export interface TerminalTail { data: Uint8Array; truncated: boolean }

// A transport delivers this cut before its subsequent deltas. Snapshot pixels
// are owned by the client, since the display can mount after delivery.
export type ConnectSnapshot = Fields<"state"> & Fields<"init_done"> & Fields<"boot_config"> &
  Fields<"bus_components"> & Fields<"host_drives"> & Fields<"load_done"> & {
    type: "connect_snapshot";
    view?: import("@sksat/mimop-component-view").BoardView;
    registered?: string[];
    inventory?: import("../nativeBoard").Inventory;
    sessionId: string;
    epoch: number;
    sequence: number;
    board: import("../wasm").Board;
    firmware: string | null;
    project?: { name: string; at: Record<string, { x: number; y: number }> } | null;
    loaded: boolean;
    resetAvailable: boolean;
    frame: DisplayFrame | null;
    terminals: { usb?: TerminalTail; uart: TerminalTail[]; rtt: TerminalTail; defmt: TerminalTail };
  };
export type SessionEvent = (EventPayload & { epoch: number }) | ConnectSnapshot;
export interface Transport {
  readonly status: SessionStatus;
  takeControl?(): void;
  resync?(): void;
  send(command: SessionCommand): void;
  // Frame bytes are borrowed for the duration of the callback.
  subscribe(event: (event: SessionEvent) => void, change: (status: SessionStatus) => void): () => void;
  close(): void;
}

export type Action = keyof Capabilities | "run";
export function blocked(status: SessionStatus, action: Action) {
  if (status.connection.state === "closed") return status.connection.reason || "Session closed";
  if (status.connection.state === "connecting") return "Connecting to the emulator";
  if (status.role === "observe") return "Observe only. Control is required for this action.";
  if (action !== "run" && !status.capabilities[action]) return status.reason ?? "This session does not allow this action.";
}
