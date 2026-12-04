import { beforeEach, describe, expect, it } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { useScenarioDraft } from "./useScenarioDraft";

describe("scenario draft", () => {
  beforeEach(() => localStorage.clear());
  it("reads and persists the board draft and derives busy", () => {
    localStorage.setItem("essiun-scenario:pico", "old");
    const { result, rerender } = renderHook(({ status }) => useScenarioDraft("pico", status), { initialProps: { status: "idle" } });
    expect(result.current.source).toBe("old");
    act(() => result.current.setSource("new"));
    expect(localStorage.getItem("essiun-scenario:pico")).toBe("new");
    rerender({ status: "loading-module" });
    expect(result.current.busy).toBe(true);
  });
  it("shows shared source without saving until the visitor edits", () => {
    localStorage.setItem("essiun-scenario:pico", "saved");
    const { result } = renderHook(() => useScenarioDraft("pico", "idle"));
    act(() => result.current.showShared("from link"));
    expect(result.current.source).toBe("from link");
    expect(result.current.touched).toBe(true);
    expect(localStorage.getItem("essiun-scenario:pico")).toBe("saved");
    act(() => result.current.setSource("edited"));
    expect(localStorage.getItem("essiun-scenario:pico")).toBe("edited");
  });
  it("does not mark a saved draft as touched on mount", () => {
    localStorage.setItem("essiun-scenario:pico", "saved");
    const { result } = renderHook(() => useScenarioDraft("pico", "idle"));
    expect(result.current.touched).toBe(false);
  });
});
