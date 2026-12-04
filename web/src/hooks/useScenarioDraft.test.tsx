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
});
