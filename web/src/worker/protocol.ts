import type { SessionCommand, EventPayload } from "../session/protocol";

export type WorkerCommand = SessionCommand | { type: "frame_return"; buffer: ArrayBuffer };
export type WorkerEvent = EventPayload;

export type ReadProject = { type: "read_project"; id: number; source: string };
export type ProjectRead = { type: "project_read"; id: number; json?: string; error?: string };
export type LoadFailed = { type: "load_failed"; message: string };
