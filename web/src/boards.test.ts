import { EmulatorBridge } from "../bindings/pkg-node/mimop_wasm";
import { BOARD_MEMORY } from "./memory/regions";
import { describe, it, expect, beforeEach } from "vitest";
import type { Board } from "./wasm";
import {
  BOARDS,
  BOARD_UART_PORTS,
  MAX_UART_PORTS,
  getBoardInfo,
  initialBoard,
  loadSavedBoard,
  saveBoard,
  showBoardInUrl,
  urlWithoutBoard,
  uartPortsForBoard,
} from "./boards";

const STORAGE_KEY = "mimop:board";

describe("BOARDS registry", () => {
  it("exposes USB controls on boards with a wired device connector", () => {
    const connected = new Set([
      "pico", "pico2", "xiao-rp2040", "xiao-rp2350", "blue-pill",
      "nucleo-h743zi2", "nucleo-h753zi", "nrf52840-dk", "nrf52840-dongle", "xiao-nrf52840", "xiao-ch32x035",
    ]);
    for (const { id } of BOARDS) {
      const bridge = new EmulatorBridge(id);
      try {
        expect(JSON.parse(bridge.input_capabilities_json()).usb, id).toBe(connected.has(id));
        expect(bridge.usb_state_json() != null, id).toBe(connected.has(id));
      } finally {
        bridge.free();
      }
    }
  });

  it("restores pending keyboard reports and CDC packets behind a USBFS hub", () => {
    const bridge = new EmulatorBridge("xiao-ch32x035");
    try {
      bridge.usb_peer("hub:keyboard,storage,cdc", new Uint8Array());
      bridge.usb_peer("input:1", Uint8Array.of(0, 0, 4, 0, 0, 0, 0, 0));
      bridge.usb_peer("sector:2:3", new Uint8Array(512).fill(42));
      bridge.usb_peer("input:3", Uint8Array.of(65));
      const state = bridge.save_state(false);
      bridge.usb_peer("detach", new Uint8Array());
      bridge.restore_state(state);
      expect(JSON.parse(bridge.usb_state_json()!).peer.ports).toMatchObject([
        { device: "keyboard", pending: 1 },
        { device: "storage" },
        { device: "cdc", pending: 1 },
      ]);
    } finally {
      bridge.free();
    }
  });

  it("has unique ids and non-empty display names", () => {
    const ids = BOARDS.map((b) => b.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const b of BOARDS) {
      expect(b.displayName.length).toBeGreaterThan(0);
    }
  });

  it.each([
    ["xiao-ch32x035", "Seeed Studio XIAO CH32X035"],
    ["nucleo-f411re", "ST Nucleo-F411RE"],
    ["nucleo-l476rg", "ST Nucleo-L476RG"],
    ["nucleo-f446re", "ST Nucleo-F446RE"],
    ["nucleo-g071rb", "ST Nucleo-G071RB"],
    ["nucleo-h743zi2", "ST Nucleo-H743ZI2"],
    ["nucleo-h753zi", "ST Nucleo-H753ZI"],
  ] as const)("offers %s with only its VCP UART", (id, displayName) => {
    expect(getBoardInfo(id)).toEqual({ id, displayName });
    expect(BOARD_UART_PORTS[id]).toEqual([0]);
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
      "xiao-ch32x035": true,
      "nrf52840-dk": true, "nrf52840-dongle": true, "xiao-nrf52840": true,
      "arduino-uno": true,
      "arduino-nano": true,
      "nucleo-f411re": true,
      "nucleo-l476rg": true,
      "nucleo-f446re": true,
      "nucleo-g071rb": true,
      "nucleo-h743zi2": true,
      "nucleo-h753zi": true,
      "blue-pill": true,
    };
    expect(BOARDS.map((b) => b.id).sort()).toEqual(
      Object.keys(everyBoard).sort(),
    );
  });
});

describe("BOARD_UART_PORTS", () => {
  it("gives each board the port list its SoC actually has", () => {
    // The `Record<Board, ...>` annotation on BOARD_UART_PORTS makes a
    // new board id a compile error there; restating the table here
    // makes changing an existing board's list a deliberate act rather
    // than a silent edit.
    expect(BOARD_UART_PORTS).toEqual({
      pico: [0, 1],
      pico2: [0, 1],
      "xiao-rp2040": [0, 1],
      "xiao-rp2350": [0, 1],
      "xiao-ch32x035": [0],
      "nrf52840-dk": [0, 1], "nrf52840-dongle": [0, 1], "xiao-nrf52840": [0, 1],
      "arduino-uno": [0],
      "arduino-nano": [0],
      "nucleo-f411re": [0],
      "nucleo-l476rg": [0],
      "nucleo-f446re": [0],
      "nucleo-g071rb": [0],
      "nucleo-h743zi2": [0],
      "nucleo-h753zi": [0],
      "blue-pill": [0, 1, 2],
    });
  });

  it("gives the XIAO RP2040 both ports despite its silkscreen", () => {
    // The Seeed breakout labels one UART pair, but the port list is a
    // property of the RP2040 die, not of the silkscreen: firmware can
    // point UART1 at any GPIO through the function-select mux. Cutting
    // the list to [0] would leave the worker never draining UART1, so
    // that firmware's output would vanish with no error anywhere —
    // and the board's own `drain_uart_tx` would still be handing it
    // out. Same reasoning for the RP2350 sibling.
    expect(BOARD_UART_PORTS["xiao-rp2040"]).toEqual([0, 1]);
    expect(BOARD_UART_PORTS["xiao-rp2350"]).toEqual([0, 1]);
  });

  it("covers exactly the boards the picker offers", () => {
    expect(Object.keys(BOARD_UART_PORTS).sort()).toEqual(
      BOARDS.map((b) => b.id).sort(),
    );
  });

  it("keeps every port within the hook's discrete state slots", () => {
    // `useEmulatorWorker` holds one useState per port up to
    // MAX_UART_PORTS. A board listing a port at or beyond that bound
    // would be drained by the worker and then dropped by the hook,
    // which is the silent-output-loss failure this whole table exists
    // to avoid. Adding another UART means adding a slot first.
    for (const [board, ports] of Object.entries(BOARD_UART_PORTS)) {
      for (const port of ports) {
        expect(Number.isInteger(port), `${board} port ${port} is an integer`)
          .toBe(true);
        expect(port, `${board} port ${port} within slots`)
          .toBeLessThan(MAX_UART_PORTS);
        expect(port, `${board} port ${port} non-negative`)
          .toBeGreaterThanOrEqual(0);
      }
      // Duplicates would drain the same port twice per state tick and
      // render two panes fighting over one stream.
      expect(new Set(ports).size, `${board} ports unique`).toBe(ports.length);
    }
  });

  it("starts each nonempty list at port 0", () => {
    for (const ports of Object.values(BOARD_UART_PORTS)) {
      if (ports.length) expect(ports[0]).toBe(0);
    }
  });
});

describe("uartPortsForBoard", () => {
  it("returns the table entry for every known board", () => {
    for (const b of BOARDS) {
      expect(uartPortsForBoard(b.id)).toBe(BOARD_UART_PORTS[b.id]);
    }
  });

  it("falls back to UART0 only for an unknown id", () => {
    // The worker receives `board` as a bare string over postMessage, so
    // this is the shape an unvalidated id takes. A `undefined` return
    // would make the drain loop throw instead.
    expect(uartPortsForBoard("not-a-board")).toEqual([0]);
    expect(uartPortsForBoard("")).toEqual([0]);
  });

  it("does not resolve inherited Object properties as boards", () => {
    // `BOARD_UART_PORTS` is an object literal, so a lookup of
    // "constructor" or "toString" would otherwise hand the drain loop a
    // Function to iterate.
    expect(uartPortsForBoard("constructor")).toEqual([0]);
    expect(uartPortsForBoard("toString")).toEqual([0]);
  });
});

describe("the board in the URL", () => {
  beforeEach(() => {
    localStorage.clear();
    history.replaceState(null, "", "/");
  });

  it("wins over the saved board, unless it names no known board", () => {
    saveBoard("pico2");
    history.replaceState(null, "", "/?board=blue-pill");
    expect(initialBoard()).toBe("blue-pill");
    history.replaceState(null, "", "/?board=not-a-board");
    expect(initialBoard()).toBe("pico2");
  });

  it("changes nothing else in the address", () => {
    history.replaceState(null, "", "/?q=1#v=1&board=pico");
    showBoardInUrl("xiao-rp2350");
    expect(location.search + location.hash).toBe("?q=1&board=xiao-rp2350#v=1&board=pico");
    expect(urlWithoutBoard(location.href)).toBe(`${location.origin}/?q=1#v=1&board=pico`);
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
    // from the picker because `XiaoRp2350` could not load or run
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

it("uses a project or a board address and strips both for sharing",()=>{
  history.replaceState(null,"","/?board=pico&x=1");
  showBoardInUrl("blue-pill","test");
  expect(location.search).toBe("?x=1&project=test");
  expect(urlWithoutBoard(location.href)).toBe(location.origin+"/?x=1");
  showBoardInUrl("pico");
  expect(location.search).toBe("?x=1&board=pico");
});

it("maps the XIAO CH32X035 flash and RAM", () => {
  expect(BOARD_MEMORY["xiao-ch32x035"].map(region => region.size)).toEqual([62 * 1024, 20 * 1024]);
});
