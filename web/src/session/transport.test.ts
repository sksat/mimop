import { act, renderHook } from "@testing-library/react";
import { it, expect } from "vitest";
import { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import { FakeTransport } from "./fake";

it("ignores stale state, callbacks from a replaced transport and events after close", () => {
  const first = new FakeTransport();
  const second = new FakeTransport();
  const { result, rerender } = renderHook((factory) => useEmulatorWorker("pico", undefined, false, factory),
    { initialProps: () => first });
  const late = first.emit;
  act(() => result.current.loadElf(new Uint8Array([1])));
  act(() => first.emit({ type: "error", epoch: 0, message: "stale" }));
  expect(result.current.loadError).toBeNull();
  rerender(() => second);
  expect(first.close).toHaveBeenCalled();
  act(() => late({ type: "error", epoch: 10, message: "retired" }));
  expect(result.current.error).toBeNull();
  act(() => second.update({ ...second.status, connection: { state: "closed", reason: "lost" } }));
  act(() => second.emit({ type: "debug_snapshot", epoch: 10, tick: 1, data: "stale" }));
  expect(result.current.debugSnapshotRaw).toBeNull();
  expect(result.current.connection).toEqual({ state: "closed", reason: "lost" });
});
