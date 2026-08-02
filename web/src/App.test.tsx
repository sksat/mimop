import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import App from "./App";
import { BOARDS } from "./boards";
import type { Board } from "./wasm";

// The real hook spins up a Web Worker and instantiates the WASM module,
// neither of which exists under jsdom. Routing is the subject here, so
// stub the hook with a ready, idle emulator.
vi.mock("./hooks/useEmulatorWorker", () => ({
  useEmulatorWorker: () => ({
    wasmReady: true,
    loaded: false,
    running: false,
    halted: false,
    haltReason: undefined,
    tick: 0,
    sysClkHz: 125_000_000,
    speed: undefined,
    targetSpeed: "unlimited" as const,
    uartOutput: "",
    rttOutput: "",
    hasDefmt: false,
    ledOn: false,
    ledRgb: undefined,
    gpio: undefined,
    warning: null,
    error: null,
    debugSnapshotRaw: undefined,
    loadElf: vi.fn(),
    run: vi.fn(),
    pause: vi.fn(),
    step: vi.fn(),
    setTargetSpeed: vi.fn(),
    pushUartRx: vi.fn(),
    dismissWarning: vi.fn(),
    subscribeDebugSnapshot: vi.fn(),
    unsubscribeDebugSnapshot: vi.fn(),
  }),
}));

const STORAGE_KEY = "essiun:board";

function boardArt(container: HTMLElement): string | null {
  return (
    container.querySelector("[data-board-art]")?.getAttribute("data-board-art") ??
    null
  );
}

describe("App board routing", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("renders the Pico 1 art for the default board", () => {
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico");
  });

  it("renders the dedicated Pico 2 art, not the Pico 1 art", () => {
    // UI-9 regression: `pico` and `pico2` used to share `PicoBoard`, so
    // switching boards left the workbench looking identical.
    localStorage.setItem(STORAGE_KEY, "pico2");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico2");
    expect(
      container.querySelector(".pico-board-svg")?.textContent,
    ).toContain("Raspberry Pi Pico 2");
  });

  it("renders the XIAO art for xiao-rp2040", () => {
    localStorage.setItem(STORAGE_KEY, "xiao-rp2040");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("xiao-rp2040");
  });

  it("renders the dedicated XIAO RP2350 art, not the XIAO RP2040 art", () => {
    // UI-10: `xiao-rp2350` used to route to `null` because the board
    // profile could not run firmware, leaving the sidebar empty.
    localStorage.setItem(STORAGE_KEY, "xiao-rp2350");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("xiao-rp2350");
    expect(container.querySelector(".pico-board-svg")?.textContent).toContain(
      "XIAO-RP2350",
    );
    // The RP2350 D3 is GPIO5 with no ADC, so its label must not be the
    // RP2040's "D3/A3" — proof the RP2350 pin table is in play.
    expect(container.querySelector('[data-pin-label="D3"]')).not.toBeNull();
    expect(container.querySelector('[data-pin-label="D3/A3"]')).toBeNull();
  });

  it("offers xiao-rp2350 in the picker and swaps to its art", () => {
    const { container } = render(<App />);
    fireEvent.change(screen.getByLabelText("Select board"), {
      target: { value: "xiao-rp2350" },
    });
    expect(boardArt(container)).toBe("xiao-rp2350");
  });

  it("renders the Arduino UNO art for arduino-uno", () => {
    localStorage.setItem(STORAGE_KEY, "arduino-uno");
    const { container } = render(<App />);
    // The UNO board has its own hand-rolled markup (no BoardRenderer and
    // therefore no data-board-art), so assert on a pin unique to it.
    expect(boardArt(container)).toBeNull();
    expect(container.querySelector('[data-pin-label="D13"]')).not.toBeNull();
  });

  it("swaps the art when the picker changes board", () => {
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico");

    // Two <select>s are on screen (board picker + speed picker), so
    // target the board one by its accessible name.
    const picker = screen.getByLabelText("Select board");
    fireEvent.change(picker, { target: { value: "pico2" } });
    expect(boardArt(container)).toBe("rp-pico2");

    fireEvent.change(screen.getByLabelText("Select board"), {
      target: { value: "arduino-uno" },
    });
    expect(boardArt(container)).toBeNull();
    expect(container.querySelector('[data-pin-label="D13"]')).not.toBeNull();
  });

  it("names the selected board in the status bar", () => {
    localStorage.setItem(STORAGE_KEY, "pico2");
    render(<App />);
    // "Board: " and the name are separate text nodes, so match on the
    // status bar's flattened text.
    const statusBar = document.querySelector(".status-bar");
    expect(statusBar?.textContent).toContain("Board: Raspberry Pi Pico 2");
  });

  it("renders every board in BOARDS without crashing", () => {
    // Guards the routing switch against a board being added to the
    // picker with no art wired up (which previously fell through to the
    // Arduino UNO instead of failing).
    for (const b of BOARDS) {
      localStorage.setItem(STORAGE_KEY, b.id);
      const { container, unmount } = render(<App />);
      expect(container.querySelector(".workbench-sidebar")?.children.length)
        .toBeGreaterThan(1);
      unmount();
    }
  });

  it("routes every Board id to its own art", () => {
    // WF-A: the runtime half of the `never` guard in `BoardArt`. The
    // guard makes a new `Board` id a compile error; this `Record<Board,
    // ...>` makes it a compile error here too, so whoever adds the id
    // has to state which art it renders — and the loop then proves the
    // switch really routes it there rather than to a neighbour's art or
    // to nothing at all. "renders without crashing" above cannot tell
    // those apart: an empty render crashes nothing.
    const expectedArt: Record<Board, string | null> = {
      pico: "rp-pico",
      pico2: "rp-pico2",
      "xiao-rp2040": "xiao-rp2040",
      "xiao-rp2350": "xiao-rp2350",
      // The UNO has hand-rolled markup with no BoardRenderer, so it
      // carries no data-board-art attribute; its D13 pin stands in.
      "arduino-uno": null,
    };

    // The map keys are `Board`, the picker offers `BOARDS` — a board in
    // one and not the other is unreachable in the UI either way.
    expect(Object.keys(expectedArt).sort()).toEqual(
      BOARDS.map((b) => b.id).sort(),
    );

    for (const [id, art] of Object.entries(expectedArt) as [
      Board,
      string | null,
    ][]) {
      localStorage.setItem(STORAGE_KEY, id);
      const { container, unmount } = render(<App />);
      expect(boardArt(container), `board art for ${id}`).toBe(art);
      if (art === null) {
        // No data-board-art to match on, so prove the UNO's own markup
        // rendered rather than an empty sidebar.
        expect(
          container.querySelector('[data-pin-label="D13"]'),
          `${id} rendered its own markup`,
        ).not.toBeNull();
      }
      unmount();
    }
  });
});
