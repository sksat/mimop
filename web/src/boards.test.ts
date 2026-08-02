import { describe, it, expect, beforeEach } from "vitest";
import type { Board } from "./wasm";
import { BOARDS, getBoardInfo, loadSavedBoard, saveBoard } from "./boards";

const STORAGE_KEY = "essiun:board";

describe("BOARDS registry", () => {
  it("has unique ids and non-empty display names", () => {
    const ids = BOARDS.map((b) => b.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const b of BOARDS) {
      expect(b.displayName.length).toBeGreaterThan(0);
    }
  });

  it("getBoardInfo resolves every listed board", () => {
    for (const b of BOARDS) {
      expect(getBoardInfo(b.id)).toEqual(b);
    }
  });
});

describe("loadSavedBoard", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("defaults to pico when nothing is persisted", () => {
    expect(loadSavedBoard()).toBe("pico");
  });

  it("round-trips every board in BOARDS", () => {
    // UI-9: the accept-list used to be a hand-written string chain that
    // could silently drift from BOARDS. Adding a board to the picker must
    // be enough to make it restorable across reloads.
    for (const b of BOARDS) {
      saveBoard(b.id);
      expect(loadSavedBoard()).toBe(b.id);
    }
  });

  it("rejects a board id that is not in BOARDS", () => {
    // `xiao-rp2350` is a valid `Board` for the WASM bridge but is
    // deliberately absent from the picker (see boards.ts). Restoring it
    // would make getBoardInfo() return undefined and crash the next
    // render. When the XIAO RP2350 profile stops being skeletal and the
    // board joins BOARDS, the first assertion here fires and this test
    // must be updated together with boards.ts.
    const hidden: Board = "xiao-rp2350";
    expect(BOARDS.some((b) => b.id === hidden)).toBe(false);
    localStorage.setItem(STORAGE_KEY, hidden);
    expect(loadSavedBoard()).toBe("pico");
  });

  it("rejects garbage persisted values", () => {
    localStorage.setItem(STORAGE_KEY, "not-a-board");
    expect(loadSavedBoard()).toBe("pico");
  });

  it("always returns an id that getBoardInfo can resolve", () => {
    for (const value of ["not-a-board", "xiao-rp2350", "pico2", ""]) {
      localStorage.setItem(STORAGE_KEY, value);
      expect(getBoardInfo(loadSavedBoard())).toBeDefined();
    }
  });

  it("falls back to pico when localStorage throws", () => {
    const original = Object.getOwnPropertyDescriptor(
      window,
      "localStorage",
    ) as PropertyDescriptor;
    Object.defineProperty(window, "localStorage", {
      configurable: true,
      get() {
        throw new Error("SecurityError: storage disabled");
      },
    });
    try {
      expect(loadSavedBoard()).toBe("pico");
      // saveBoard must swallow the same failure, not propagate it.
      expect(() => saveBoard("pico2")).not.toThrow();
    } finally {
      Object.defineProperty(window, "localStorage", original);
    }
  });
});
