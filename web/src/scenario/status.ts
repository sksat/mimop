import type { EditorMarker } from "../components/scenario/editor";

export interface Site {
  file: string;
  line: number;
  column: number;
}

export interface Failure {
  kind?: string;
  message?: string;
  site?: Site | null;
  pending?: Array<{ description: string; deadline?: number | null; site?: Site | null }>;
  uart_tail?: string[][];
  recent_gpio?: Array<{ tick: number; pin: number; level: boolean }>;
}

export function diagnosticsOf(values: unknown[]): EditorMarker[] {
  return values.flatMap((value) => {
    if (!value || typeof value !== "object") return [];
    const diagnostic = value as Partial<EditorMarker>;
    if (typeof diagnostic.line !== "number" || typeof diagnostic.column !== "number") return [];
    return [{
      line: diagnostic.line,
      column: diagnostic.column,
      message: String(diagnostic.message ?? "Compile error"),
    }];
  });
}

export function scenarioStatusLabel(status: string, tick: number, sysClkHz: number, passed: boolean | undefined, failureKind: string | undefined): string {
  switch (status) {
    case "running": return `Running at ${(tick / sysClkHz * 1000).toFixed(2)} ms`;
    case "done": return passed ? "Passed" : `Failed: ${failureKind ?? "unknown"}`;
    case "compile-error": return "Compile error";
    case "loading-module": return "Loading scenario module";
    case "stopped": return "Stopped";
    case "error": return "Error";
    default: return "Idle";
  }
}
