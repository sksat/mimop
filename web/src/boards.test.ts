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

  it("lists every board the WASM bridge can construct", () => {
    // UI-10: the picker is the only way to reach a board, so a `Board`
    // id the bridge accepts but the picker omits is unreachable. The
    // `Record<Board, true>` makes TypeScript itself enforce the left
    // side (a new union member fails to compile until it is listed);
    // the assertion enforces the right side (BOARDS must cover it).
    const everyBoard: Record<Board, true> = {
      pico: true,
      pico2: true,
      "xiao-rp2040": true,
      "xiao-rp2350": true,
      "arduino-uno": true,
    };
    expect(BOARDS.map((b) => b.id).sort()).toEqual(
      Object.keys(everyBoard).sort(),
    );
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

  it("restores xiao-rp2350 now that the picker lists it", () => {
    // UI-10 inverts the UI-9 invariant: `xiao-rp2350` used to be hidden
    // from the picker because `XiaoRp2350System` could not load or run
    // firmware. It now delegates to `Rp2350System` like the Pico 2, so
    // the board is selectable and must survive a reload. If the board is
    // ever pulled back out of BOARDS this fails loudly instead of
    // silently regressing the picker.
    const board: Board = "xiao-rp2350";
    expect(BOARDS.some((b) => b.id === board)).toBe(true);
    localStorage.setItem(STORAGE_KEY, board);
    expect(loadSavedBoard()).toBe(board);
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
