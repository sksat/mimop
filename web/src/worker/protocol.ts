import type { SessionCommand, EventPayload } from "../session/protocol";
import type { NetworkPlan } from "../samples";

export type WorkerCommand = SessionCommand | { type: "frame_return"; buffer: ArrayBuffer };
export type WorkerEvent = EventPayload;

export type ReadProject = { type: "read_project"; id: number; source: string };
export type ProjectRead = { type: "project_read"; id: number; json?: string; error?: string };
export type LoadFailed = { type: "load_failed"; message: string };

/** Several boards share a worker. Their commands and events name the board by its place. */
export type OpenNetwork = { type: "open_network"; network: NetworkPlan };
export type MemberCommand = { member: number; command: WorkerCommand };
export type MemberEvent = { member: number; event: WorkerEvent & { epoch: number } };
