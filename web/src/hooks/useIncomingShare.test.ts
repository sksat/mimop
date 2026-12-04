import { renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useIncomingShare } from "./useIncomingShare";

afterEach(() => {
  vi.restoreAllMocks();
  history.replaceState(null, "", "/");
});

describe("useIncomingShare", () => {
  it("returns none for an absent fragment", () => {
    history.replaceState(null, "", "/app?q=1");
    expect(renderHook(useIncomingShare).result.current.status).toBe("none");
  });

  it("decodes a link and removes its fragment while keeping path and query", async () => {
    history.replaceState(null, "", "/app?q=1#v=1&board=pico&sample=blink");
    const replace = vi.spyOn(history, "replaceState");
    const { result } = renderHook(useIncomingShare);
    expect(result.current.status).toBe("pending");
    await waitFor(() => expect(result.current.status).toBe("ready"));
    expect(result.current.state).toMatchObject({ board: "pico", sample: "blink" });
    await waitFor(() => expect(location.hash).toBe(""));
    expect(replace).toHaveBeenCalledWith(history.state, "", "/app?q=1");
  });

  it("reports invalid links and removes the fragment", async () => {
    history.replaceState(null, "", "/app?q=1#v=1&board=unknown");
    const { result } = renderHook(useIncomingShare);
    await waitFor(() => expect(result.current.status).toBe("error"));
    expect(result.current.error).toMatch(/Unknown board/);
    expect(location.pathname + location.search + location.hash).toBe("/app?q=1");
  });

  it("leaves unrelated hashes untouched", () => {
    history.replaceState(null, "", "/app?q=1#section");
    expect(renderHook(useIncomingShare).result.current.status).toBe("none");
    expect(location.hash).toBe("#section");
  });
});
