import type { EventPayload } from "../session/protocol";

export type ScenarioStatus = "idle" | "loading-module" | "running" | "done" | "stopped" | "compile-error" | "error";
export interface ScenarioClientState {
  status: ScenarioStatus;
  result: Extract<EventPayload, { type: "scenario_done" }> | null;
  diagnostics: unknown[];
  types: string | null;
  error: string | null;
}
export const initialScenarioClientState: ScenarioClientState = {
  status: "idle", result: null, diagnostics: [], types: null, error: null,
};
export type ScenarioClientAction =
  | { type: "init" | "load" | "run" | "stop_loading" | "force_stop" }
  | { type: "message"; event: EventPayload; epoch: number; compileRequestId: number };

export function scenarioMessageAccepted(event: EventPayload, epoch: number): boolean {
  return event.type === "scenario_progress" && event.epoch >= epoch;
}

export function scenarioClientReducer(state: ScenarioClientState, action: ScenarioClientAction): ScenarioClientState {
  switch (action.type) {
    case "init": return { ...initialScenarioClientState };
    case "load": return { ...state, status: "idle", result: null, diagnostics: [], error: null };
    case "run": return { ...state, status: "loading-module", result: null, diagnostics: [], error: null };
    case "stop_loading": return { ...state, status: "stopped" };
    case "force_stop": return { ...state, status: "error", error: "Scenario did not stop; emulator state was reset." };
    case "message": {
      const event = action.event;
      switch (event.type) {
        case "scenario_started":
          return (state.status === "loading-module" || state.status === "idle") && event.epoch >= action.epoch ? { ...state, status: "running" } : state;
        case "scenario_progress": return state;
        case "scenario_done": return event.epoch >= action.epoch ? { ...state, result: event, status: "done" } : state;
        case "scenario_stopped": return event.epoch >= action.epoch ? { ...state, status: "stopped" } : state;
        case "scenario_compile_error": return event.epoch >= action.epoch ? { ...state, diagnostics: event.diagnostics, status: "compile-error" } : state;
        case "scenario_compiled": return event.requestId === action.compileRequestId ? { ...state, diagnostics: event.diagnostics, status: state.status === "compile-error" && event.diagnostics.length === 0 ? "idle" : state.status } : state;
        case "scenario_types": return { ...state, types: event.dts };
        case "scenario_error": return event.epoch >= action.epoch ? { ...state, error: event.message, status: "error" } : state;
        case "scenario_fatal": return { ...state, error: `Scenario aborted: ${event.message}; emulator state was reset.`, status: "error" };
        default: return state;
      }
    }
  }
}

export function scenarioIsBusy(status: ScenarioStatus): boolean {
  return status === "running" || status === "loading-module";
}
