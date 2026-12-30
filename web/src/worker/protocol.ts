import type { SessionCommand, EventPayload } from "../session/protocol";

export type WorkerCommand = SessionCommand | { type: "frame_return"; buffer: ArrayBuffer };
export type WorkerEvent = EventPayload;
