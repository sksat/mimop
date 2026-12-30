import type { DebugSnapshotEnvelope } from "../session/protocol";

/**
 * Defensive parser for the UI-5 debug snapshot envelope.
 *
 * Returns `null` on malformed JSON, missing top-level keys, or a
 * `schema_version` bump the drawer doesn't know how to render. Kept
 * pure and standalone (no component dependencies) so `DebugDrawer.tsx`
 * stays fast-refresh friendly.
 */
export function parseDebugSnapshot(raw: string): DebugSnapshotEnvelope | null {
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!value || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  if (v.schema_version !== 1) return null;
  if (typeof v.board !== "string") return null;
  if (typeof v.tick !== "number") return null;
  return v as unknown as DebugSnapshotEnvelope;
}
