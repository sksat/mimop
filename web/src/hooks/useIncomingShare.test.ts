import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useIncomingShare } from "./useIncomingShare";

afterEach(() => {
  vi.restoreAllMocks();
  history.replaceState(null, "", "/");
});

describe("useIncomingShare", () => {
  it("returns none for an absent fragment", () => {
    history.replaceState(null, "", "/app?q=1");
    expect(renderHook(() => useIncomingShare("pico")).result.current.gate).toBe(false);
  });

  it("decodes a link and removes its fragment while keeping path and query", async () => {
    history.replaceState(null, "", "/app?q=1#v=1&board=pico&sample=blink");
    const replace = vi.spyOn(history, "replaceState");
    const { result } = renderHook(() => useIncomingShare("pico"));
    expect(result.current.gate).toBe(true);
    await waitFor(() => expect(result.current.stateToApply).toMatchObject({ board: "pico", sample: "blink" }));
    expect(result.current.gate).toBe(false);
    await waitFor(() => expect(location.hash).toBe(""));
    expect(replace).toHaveBeenCalledWith(history.state, "", "/app?q=1");
  });

  it("reports invalid links and removes the fragment", async () => {
    history.replaceState(null, "", "/app?q=1#v=1&board=unknown");
    const { result } = renderHook(() => useIncomingShare("pico"));
    await waitFor(() => expect(result.current.error).toMatch(/Unknown board/));
    expect(result.current.error).toMatch(/Unknown board/);
    expect(location.pathname + location.search + location.hash).toBe("/app?q=1");
  });

  it("identifies a missing board in a copied workbench URL", () => {
    history.replaceState(null, "", "/?board=panel");
    const { result } = renderHook(() => useIncomingShare("pico"));
    expect(result.current.error).toContain("Unknown board panel");
    expect(result.current.stateToApply).toBeUndefined();
  });

  it("leaves unrelated hashes untouched", () => {
    history.replaceState(null, "", "/app?q=1#section");
    expect(renderHook(() => useIncomingShare("pico")).result.current.gate).toBe(false);
    expect(location.hash).toBe("#section");
  });

  it("gates a board switch and consumes the link once", async () => {
    history.replaceState(null, "", "/#v=1&board=pico2&sample=blink");
    const onBoard = vi.fn();
    const { result, rerender } = renderHook(({ board }) => useIncomingShare(board, onBoard),
      { initialProps: { board: "pico" as "pico" | "pico2" } });
    await waitFor(() => expect(onBoard).toHaveBeenCalledWith("pico2"));
    expect(result.current.gate).toBe(true);
    rerender({ board: "pico2" });
    expect(result.current.gate).toBe(false);
    expect(result.current.stateToApply?.sample).toBe("blink");
    act(() => result.current.consume());
    expect(result.current.stateToApply).toBeUndefined();
    rerender({ board: "pico" });
    rerender({ board: "pico2" });
    expect(result.current.stateToApply).toBeUndefined();
  });

  it("reloads for a pasted share hash but ignores other hashes", () => {
    const reload = vi.fn();
    const spy = vi.spyOn(window, "addEventListener");
    renderHook(() => useIncomingShare("pico"));
    const handler = spy.mock.calls.find(([name]) => name === "hashchange")?.[1] as EventListener;
    expect(handler).toBeDefined();
    vi.stubGlobal("location", { hash: "#section", reload });
    handler(new Event("hashchange"));
    expect(reload).not.toHaveBeenCalled();
    vi.stubGlobal("location", { hash: "#board=pico", reload });
    handler(new Event("hashchange"));
    expect(reload).toHaveBeenCalledOnce();
    vi.unstubAllGlobals();
  });
});
