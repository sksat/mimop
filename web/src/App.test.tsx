import { Arrangement } from "./workbench/arrangement";
import { TerminalSession } from "./terminal/session";
import { Board as BoardDrawing } from "@sksat/mimop-component-view";
import { Controls } from "./components/Controls";
vi.mock("@sksat/mimop-component-view", { spy: true });
vi.mock("./components/Controls", { spy: true });
vi.mock("./terminal/mount", () => ({
  keyboardHelp: "Tab",
  mountTerminal: () => ({ dispose: vi.fn(), follow: vi.fn() }),
}));
import { act, render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, beforeEach, vi } from "vitest";
import { stateEnvelope } from "./share/stateEnvelopeFixture";
import App from "./App";
import { BOARDS, BOARD_UART_PORTS, getBoardInfo } from "./boards";
import type { Board } from "./wasm";
import type { RecordingState } from "./recording/log";
import { initialScenarioClientState } from "./hooks/scenarioClient";

/**
 * WF-D: the emulator hook is stubbed, but tests need to reach into the
 * stub — to see which port a terminal's `onSend` targets, and to feed
 * per-port output. `hookState` is the mutable handle; `beforeEach`
 * resets it so a test's overrides never leak into the next one.
 */
const hookState = {
  wasmReady: true,
  terminals: new TerminalSession(),
  loaded: false,
  inputCaps: undefined as { gpioDriveLo: number; gpioDriveHi: number; buttons: string[]; adcChannels: number; uartPorts: number; ethernet: boolean; reset: boolean } | undefined,
  recording: undefined as RecordingState | undefined,
  scenarioAvailable: false,
  tick: 0,
  sendBoardInput: vi.fn(),
  uiState: null as string | null,
  rttAvailable: null as boolean | null,
  error: null as string | null,
  warning: null as string | null,
  sampleError: null as string | null,
  samplesError: false,
  retrySamples: vi.fn(),
  run: vi.fn(),
  pushUartRx: vi.fn(),
  loadSelectedSample: vi.fn(),
  loadSampleById: vi.fn(async () => ({ id: "blink", title: "Blink", file: "blink.elf" })),
  loadFile: vi.fn(),
  setTargetSpeed: vi.fn(),
  loadElf: vi.fn(),
  restoreState: vi.fn(),
};

vi.mock("./hooks/useSampleLoader", () => ({
  useSampleLoader: () => ({
    arrangement: new Arrangement(),
    projects: [],
    samples: [{
      id: "rp2040-blink", boards: ["pico"], title: "Blink",
      description: "Toggles LED", file: "blink.elf", size: 1,
      sha256: "abc", license: "MPL-2.0", source: ["blink.s"],
    }],
    samplesError: hookState.samplesError,
    retrySamples: hookState.retrySamples,
    loadSelectedSample: hookState.loadSelectedSample,
    loadSampleById: hookState.loadSampleById,
    loadFile: hookState.loadFile,
    source: null,
    retry: vi.fn(),
  }),
}));

// The real hook spins up a Web Worker and instantiates the WASM module,
// neither of which exists under jsdom. Routing is the subject here, so
// stub the hook with a ready, idle emulator.
vi.mock("./hooks/useEmulatorWorker", () => ({
  useEmulatorWorker: () => ({
    terminals: hookState.terminals,
    wasmReady: hookState.wasmReady,
    get loaded() { return hookState.loaded; },
    inputCaps: hookState.inputCaps,
    recording: hookState.recording,
    scenario: hookState.scenarioAvailable ? initialScenarioClientState : undefined,
    sendBoardInput: hookState.sendBoardInput,
    pendingDrives: new Map(),
    runScenario: vi.fn(),
    stopScenario: vi.fn(),
    compileScenario: vi.fn(),
    requestScenarioTypes: vi.fn(),
    uiState: hookState.uiState ?? (hookState.loaded ? "ready" : "no-firmware"),
    get fileName() { return hookState.loaded ? "blink.elf" : null; },
    loadError: null,
    loadErrorKind: null,
    running: hookState.uiState === "running",
    halted: false,
    haltReason: undefined,
    tick: hookState.tick,
    sysClkHz: 125_000_000,
    speed: undefined,
    targetSpeed: "unlimited" as const,
    rttAvailable: hookState.rttAvailable,
    ledOn: false,
    ledRgb: undefined,
    gpio: undefined,
    warning: hookState.warning,
    sampleError: hookState.sampleError,
    dismissSampleError: vi.fn(),
    error: hookState.error,
    dismissError: vi.fn(),
    debugSnapshotRaw: undefined,
    bootConfig: { mmio: "strict" as const, components: [], bootRom: null },
    bootConfigReady: true,
    busComponents: { supported: false, components: [], error: null },
    acceptedComponentSpecs: [],
    setComponents: vi.fn(),
    bootSettingBusy: false,
    liveBoot: { mode: "direct" as const, mmio: "strict" as const },
    mmioWarnings: [],
    bootNotice: null,
    setMmioPolicy: vi.fn(),
    setBootRom: vi.fn(),
    setBootRomForRestore: vi.fn(),
    clearBootRom: vi.fn(),
    loadElf: hookState.loadElf,
    failFileRead: vi.fn(),
    restoreState: hookState.restoreState,
    finishFileRead: vi.fn(),
    beginFileRead: vi.fn(() => true),
    loadInProgress: false,
    retryLoad: vi.fn(),
    beginSampleLoad: vi.fn(),
    failSampleLoad: vi.fn(),
    run: hookState.run,
    pause: vi.fn(),
    step: vi.fn(),
    setTargetSpeed: hookState.setTargetSpeed,
    pushUartRx: hookState.pushUartRx,
    dismissWarning: vi.fn(),
    subscribeDebugSnapshot: vi.fn(),
    unsubscribeDebugSnapshot: vi.fn(),
  }),
}));

function openOn(board: Board) {
  history.replaceState(null, "", `?board=${board}`);
}

function boardArt(container: HTMLElement): string | null {
  return (
    container.querySelector("[data-board-art]")?.getAttribute("data-board-art") ??
    null
  );
}

beforeEach(() => {
  hookState.wasmReady = true;
  hookState.loaded = false;
  hookState.inputCaps = undefined;
  hookState.recording = undefined;
  hookState.scenarioAvailable = false;
  hookState.tick = 0;
  hookState.sendBoardInput = vi.fn();
  hookState.uiState = null;
  hookState.rttAvailable = null;
  hookState.terminals = new TerminalSession();
  hookState.error = null;
  hookState.warning = null;
  hookState.sampleError = null;
  hookState.samplesError = false;
  hookState.retrySamples = vi.fn();
  hookState.pushUartRx = vi.fn();
  hookState.loadSampleById = vi.fn(async () => ({ id: "blink", title: "Blink", file: "blink.elf" }));
  hookState.loadFile = vi.fn();
  hookState.restoreState = vi.fn().mockResolvedValue({ firmware: null, tick: 42 });
  hookState.setTargetSpeed = vi.fn();
  history.replaceState(null, "", "/");
});

it("opens a renamed snapshot on the saved board without firmware", async () => {
  openOn("pico2");
  render(<App />);
  const bytes = Uint8Array.from(stateEnvelope("rp-pico", 2));
  fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File([bytes], "renamed.bin")] } });
  await waitFor(() => expect(hookState.restoreState).toHaveBeenCalledWith(bytes));
  expect(hookState.restoreState).toHaveBeenCalledOnce();
  expect(location.search).toBe("?board=pico");
  expect(hookState.loadFile).not.toHaveBeenCalled();
});

it("keeps a truncated snapshot out of the firmware loader and accepts a retry", async () => {
  openOn("pico");
  render(<App />);
  const input = screen.getByLabelText("Firmware file");
  fireEvent.change(input, { target: { files: [new File(["MIMOPSAV"], "broken.bin")] } });
  expect(await screen.findByRole("alert")).toHaveTextContent("Truncated snapshot");
  expect(hookState.loadFile).not.toHaveBeenCalled();
  expect(hookState.restoreState).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Dismiss snapshot error" }));
  expect(screen.queryByRole("alert")).toBeNull();
  const bytes = Uint8Array.from(stateEnvelope());
  fireEvent.change(input, { target: { files: [new File([bytes], "retry.state")] } });
  await waitFor(() => expect(hookState.restoreState).toHaveBeenCalledWith(bytes));
});

it("uses file contents even when a firmware file is named .state", async () => {
  render(<App />);
  const bytes = new Uint8Array([1, 2]);
  fireEvent.change(screen.getByLabelText("Firmware file"), { target: { files: [new File([bytes], "demo.state")] } });
  await waitFor(() => expect(hookState.loadFile).toHaveBeenCalledWith(bytes, "demo.state"));
  expect(hookState.restoreState).not.toHaveBeenCalled();
});

function openFirmware() {
  // jsdom lacks the native Popover API.
  document.getElementById("firmware-menu")!.removeAttribute("popover");
}

describe("workbench focus and terminal state", () => {
  it("does not focus Run after a cancelled empty-state chooser and toolbar load", () => {
    const { rerender } = render(<App />);
    openFirmware();
    fireEvent.click(screen.getByRole("button", { name: "Choose file" }));
    const load = screen.getByRole("button", { name: "Open file…" });
    load.focus();
    fireEvent.click(load);
    hookState.uiState = "loading";
    rerender(<App />);
    hookState.loaded = true;
    hookState.uiState = "ready";
    rerender(<App />);
    expect(load).toHaveFocus();
    expect(screen.getByRole("button", { name: "Run" })).not.toHaveFocus();
  });

  it("focuses Run when an empty-state sample finishes loading", () => {
    const { rerender } = render(<App />);
    openFirmware();
    fireEvent.click(screen.getByRole("button", { name: "Blink: Toggles LED" }));
    hookState.uiState = "loading";
    rerender(<App />);
    hookState.loaded = true;
    hookState.uiState = "ready";
    rerender(<App />);
    expect(screen.getByRole("button", { name: "Run" })).toHaveFocus();
  });
  it("places empty-state actions before the board in DOM order", () => {
    const { container } = render(<App />);
    const empty = container.querySelector(".elf-samples")!;
    const board = container.querySelector(".workbench-sidebar")!;
    const output = container.querySelector(".uart-container")!;
    expect(
      empty.compareDocumentPosition(board) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      board.compareDocumentPosition(output) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });
  it("keeps an unsent UART draft and line ending across a reset epoch", () => {
    hookState.loaded = true;
    const { rerender } = render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "Send line" }));
    fireEvent.change(screen.getByRole("textbox", { name: "Send to UART0" }), {
      target: { value: "draft" },
    });
    fireEvent.change(screen.getByRole("combobox", { name: "Line ending" }), {
      target: { value: "crlf" },
    });
    act(() => hookState.terminals.reset(1));
    rerender(<App />);
    expect(screen.getByRole("textbox", { name: "Send to UART0" })).toHaveValue("draft");
    expect(screen.getByRole("combobox", { name: "Line ending" })).toHaveValue("crlf");
  });
  it("shows the RTT capability note without warning semantics", () => {
    hookState.rttAvailable = false;
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "Terminal actions" }));
    const note = screen.getByText(/RTT: not used/);
    expect(note).not.toHaveClass("warning-banner");
    expect(note).not.toHaveAttribute("role", "alert");
  });
  it("offers a quiet retry when the sample manifest cannot load", () => {
    hookState.samplesError = true;
    render(<App />);
    openFirmware();
    const note = screen.getByText(/Samples could not be loaded/);
    expect(note).not.toHaveAttribute("role", "alert");
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(hookState.retrySamples).toHaveBeenCalledOnce();
  });
  it("focuses Try again after an empty-state load fails", () => {
    const { rerender } = render(<App />);
    openFirmware();
    fireEvent.click(screen.getByRole("button", { name: "Blink: Toggles LED" }));
    hookState.uiState = "loading";
    rerender(<App />);
    hookState.uiState = "load-failed";
    rerender(<App />);
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
  });
});

describe("App board routing", () => {
  beforeEach(() => {
    localStorage.clear();
    history.replaceState(null, "", "/");
  });

  it("renders an inert board immediately and delays the loading label", () => {
    vi.useFakeTimers();
    try {
      openOn("pico2");
      hookState.wasmReady = false;
      const { container, rerender } = render(<App />);
      expect(boardArt(container)).toBe("rp-pico2");
      expect(container.querySelector(".workbench[inert] .dock")).toBeInTheDocument();
      expect(container.querySelector(".emulator-state")).toHaveTextContent("No firmware");
      act(() => vi.advanceTimersByTime(400));
      expect(container.querySelector(".emulator-state")).toHaveTextContent("Loading");
      expect(container.querySelector(".elf-loading")).toBeNull();
      hookState.wasmReady = true;
      rerender(<App />);
      expect(container.querySelector(".workbench")).not.toHaveAttribute("inert");
      expect(container.querySelector(".emulator-state")).toHaveTextContent("No firmware");
    } finally { vi.useRealTimers(); }
  });

  it("renders the Pico 1 art for the default board", () => {
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico");
  });

  it("renders the dedicated Pico 2 art, not the Pico 1 art", () => {
    // UI-9 regression: `pico` and `pico2` used to share `PicoBoard`, so
    // switching boards left the workbench looking identical.
    openOn("pico2");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico2");
    expect(
      container.querySelector(".pico-board-svg")?.textContent,
    ).toContain("Raspberry Pi Pico 2");
  });

  it("renders the XIAO art for xiao-rp2040", () => {
    openOn("xiao-rp2040");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("xiao-rp2040");
  });

  it("renders the dedicated XIAO RP2350 art, not the XIAO RP2040 art", () => {
    // UI-10: `xiao-rp2350` used to route to `null` because the board
    // profile could not run firmware, leaving the sidebar empty.
    openOn("xiao-rp2350");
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
    chooseBoard("xiao-rp2350");
    expect(boardArt(container)).toBe("xiao-rp2350");
  });

  it.each([
    ["nucleo-f411re", "LD2", "ST-LINK mini-USB"],
    ["nucleo-l476rg", "LD2", "ST-LINK mini-USB"],
    ["nucleo-f446re", "LD2", "ST-LINK mini-USB"],
    ["nucleo-g071rb", "LD4", "ST-LINK USB"],
    ["nucleo-h743zi2", "LD1", "ST-LINK V3"],
    ["nucleo-h753zi", "LD1", "ST-LINK V3"],
  ])("renders %s with B1 and the board LED", (id, led, usb) => {
    hookState.inputCaps = { gpioDriveLo: 0, gpioDriveHi: 0, buttons: ["B1"], adcChannels: 0, uartPorts: 1, ethernet: false, reset: true };
    const { container } = render(<App />);
    chooseBoard(id);
    expect(boardArt(container)).toBe(id);
    expect(container.querySelector(".pico-board-svg")?.textContent).toContain(usb);
    expect(container.querySelector(".led-status-text")?.textContent).toContain(led);
    expect(screen.getByRole("button", { name: "B1 (user button)" })).toBeDefined();
  });

  it("selects Blue Pill with three independent UART panes", () => {
    const outputs = ["first", "second", "third"];
    outputs.forEach((text, port) => hookState.terminals.uart[port].append(text));
    const { container } = render(<App />);
    chooseBoard("blue-pill");
    expect(boardArt(container)).toBe("blue-pill");
    outputs.forEach((output, port) => {
      expect(screen.getByLabelText(`UART${port} output`)).toHaveValue(output);
    });
  });

  it("renders the Arduino UNO art for arduino-uno", () => {
    openOn("arduino-uno");
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("arduino-uno");
    expect(container.querySelector('[data-pin-label="D13/SCK"]')).not.toBeNull();
  });

  it("swaps the art when the picker changes board", () => {
    const { container } = render(<App />);
    expect(boardArt(container)).toBe("rp-pico");

    chooseBoard("pico2");
    expect(boardArt(container)).toBe("rp-pico2");

    chooseBoard("arduino-uno");
    expect(boardArt(container)).toBe("arduino-uno");
    expect(container.querySelector('[data-pin-label="D13/SCK"]')).not.toBeNull();
  });

  it("shows the selected board in the toolbar", () => {
    openOn("pico2");
    render(<App />);
    expect(boardButton()).toHaveAttribute("data-board", "pico2");
  });

  it("renders every board in BOARDS without crashing", () => {
    // Guards the routing switch against a board being added to the
    // picker with no art wired up (which previously fell through to the
    // Arduino UNO instead of failing).
    for (const b of BOARDS) {
      openOn(b.id);
      const { container, unmount } = render(<App />);
      expect(container.querySelector(".workbench-sidebar")?.children.length)
        .toBeGreaterThan(0);
      expect(container.querySelector(".workbench-toolbar")?.textContent)
        .toContain("Firmware");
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
    const expectedArt: Record<Board, string> = {
      pico: "rp-pico",
      pico2: "rp-pico2",
      "xiao-rp2040": "xiao-rp2040",
      "xiao-rp2350": "xiao-rp2350",
      "xiao-ch32x035": "xiao-ch32x035",
      "nrf52840-dk": "nrf52840-dk",
      "nrf52840-dongle": "nrf52840-dongle",
      "xiao-nrf52840": "xiao-nrf52840",
      "arduino-uno": "arduino-uno",
      "arduino-nano": "arduino-nano",
      "nucleo-f411re": "nucleo-f411re",
      "nucleo-l476rg": "nucleo-l476rg",
      "nucleo-f446re": "nucleo-f446re",
      "nucleo-g071rb": "nucleo-g071rb",
      "nucleo-h743zi2": "nucleo-h743zi2",
      "nucleo-h753zi": "nucleo-h753zi",
      "blue-pill": "blue-pill",
    };

    // The map keys are `Board`, the picker offers `BOARDS` — a board in
    // one and not the other is unreachable in the UI either way.
    expect(Object.keys(expectedArt).sort()).toEqual(
      BOARDS.map((b) => b.id).sort(),
    );

    for (const [id, art] of Object.entries(expectedArt) as [Board, string][]) {
      openOn(id);
      const { container, unmount } = render(<App />);
      expect(boardArt(container), `board art for ${id}`).toBe(art);
      unmount();
    }
  });
});

describe("workbench setup", () => {
  it("disables empty-state samples while a file read is pending", () => {
    render(<App />);
    openFirmware();
    const file = new File(["elf"], "pending.elf");
    vi.spyOn(file, "arrayBuffer").mockReturnValue(new Promise(() => {}));
    fireEvent.change(screen.getByLabelText("Firmware file"), {
      target: { files: [file] },
    });
    expect(screen.getByRole("button", { name: "Blink: Toggles LED" }))
      .toHaveAttribute("aria-disabled", "true");
    expect(screen.getByRole("button", { name: "Choose file" }))
      .toBeDisabled();
  });
  it("offers Blink, file, board and sample actions on first visit", () => {
    render(<App />);
    openFirmware();
    const empty = screen.getByRole("region", { name: "Samples" });
    expect(screen.getByRole("button", { name: "Run Blink" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Change board" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Choose file" })).toBeEnabled();
    expect(empty.querySelector(".elf-sample-row")).toHaveTextContent("Blink");
    expect(screen.getByRole("group", { name: "Emulator controls" })).toHaveTextContent("Open file…");
    expect(screen.getByRole("button", { name: "Firmware" })).toHaveTextContent("None");
  });

  it("places setup, run, state and hint inside the toolbar", () => {
    render(<App />);
    const toolbar = screen.getByRole("group", { name: "Emulator controls" });
    expect(toolbar.querySelector(".toolbar-setup")).toBeInTheDocument();
    expect(toolbar.querySelector(".toolbar-run")).toBeInTheDocument();
    expect(toolbar.querySelector(".toolbar-hint")).toHaveTextContent("Load firmware to enable Run and Step");
    expect(toolbar.querySelector(".emulator-state")).toHaveTextContent("No firmware");
    expect(toolbar.querySelector(".tick-display")).toHaveTextContent("0 ticks");
  });

  it("describes the disabled Run button with the toolbar hint", () => {
    render(<App />);
    const run = screen.getByRole("button", { name: "Run" });
    expect(run).toBeDisabled();
    expect(run).toHaveAccessibleDescription("Load firmware to enable Run and Step");
    expect(document.querySelectorAll("#run-step-hint")).toHaveLength(1);
  });
});

describe("WF-D: UART channels", () => {
  beforeEach(() => {
    localStorage.clear();
    history.replaceState(null, "", "/");
  });

  function paneLabels(): string[] {
    return screen.queryAllByText(/^UART\d+$/)
      .map((el) => el.textContent?.match(/^UART\d+/)?.[0] ?? "");
  }

  it("lists both ports before receiving output", () => {
    openOn("pico");
    render(<App />);
    expect(paneLabels()).toEqual([
      "UART0",
      "UART1",
    ]);
  });

  it("mounts only UART0 on a single-USART board", () => {
    openOn("arduino-uno");
    render(<App />);
    expect(paneLabels()).toEqual(["UART0"]);
    expect(screen.queryByRole("button", { name: "UART0" })).toBeNull();
  });

  it("mounts a pane for every port in BOARD_UART_PORTS, on every board", () => {
    // Ties the rendered panes to the table rather than to a hardcoded
    // count, so adding a port to a board cannot leave its output with
    // nowhere to display.
    for (const b of BOARDS) {
      openOn(b.id);
      const { unmount } = render(<App />);
      expect(paneLabels(), `panes for ${b.id}`).toEqual(
        BOARD_UART_PORTS[b.id].map((p) => `UART${p}`),
      );
      unmount();
    }
  });

  it("does not redraw the board or controls on UART traffic", async () => {
    openOn("pico");
    render(<App />);
    expect(BoardDrawing).toHaveBeenCalled();
    expect(Controls).toHaveBeenCalled();
    vi.mocked(BoardDrawing).mockClear();
    vi.mocked(Controls).mockClear();
    act(() => hookState.terminals.uart[0].append("first"));
    act(() => hookState.terminals.uart[0].append(" second"));
    await waitFor(() => expect(screen.getByLabelText("UART0 output")).toHaveValue("first second"));
    expect(BoardDrawing).not.toHaveBeenCalled();
    expect(Controls).not.toHaveBeenCalled();
  });

  it("routes each port's output to its own pane", () => {
    openOn("pico");
    const outputs = ["zero-side", "one-side"];
    outputs.forEach((text, port) => hookState.terminals.uart[port].append(text));
    render(<App />);
    expect(screen.getByLabelText("UART0 output")).toHaveValue(
      "zero-side",
    );
    expect(screen.getByLabelText("UART1 output")).toHaveValue(
      "one-side",
    );
  });

  it("gives every UART pane an RX input", () => {
    openOn("pico");
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "Send line" }));
    fireEvent.click(screen.getByRole("button", { name: /UART1/ }));
    expect(screen.getByLabelText("Send to UART0")).toBeInTheDocument();
    expect(screen.getByLabelText("Send to UART1")).toBeInTheDocument();
  });

  it("sends UART1 input to port 1, not port 0", () => {
    // The closure-capture trap: building `onSend` inline in the JSX
    // with a shared loop variable, or reusing one hardcoded
    // `pushUartRx(0, …)` for every pane, both make typing into the
    // UART1 pane inject into UART0's RX FIFO — silently, since the
    // firmware just sees bytes on the wrong port.
    openOn("pico");
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: /UART1/ }));

    fireEvent.click(screen.getByRole("button", { name: "Send line" }));
    fireEvent.change(screen.getByLabelText("Send to UART1"), {
      target: { value: "to-one" },
    });
    fireEvent.keyDown(screen.getByLabelText("Send to UART1"), {
      key: "Enter",
    });

    expect(hookState.pushUartRx).toHaveBeenCalledTimes(1);
    const [port, bytes] = hookState.pushUartRx.mock.calls[0] as [
      number,
      Uint8Array,
    ];
    expect(port).toBe(1);
    expect(new TextDecoder().decode(bytes)).toBe("to-one\n");
  });

  it("sends UART0 input to port 0", () => {
    openOn("pico");
    render(<App />);
    fireEvent.click(screen.getByRole("button", { name: "Send line" }));

    fireEvent.change(screen.getByLabelText("Send to UART0"), {
      target: { value: "to-zero" },
    });
    fireEvent.keyDown(screen.getByLabelText("Send to UART0"), {
      key: "Enter",
    });

    expect(hookState.pushUartRx.mock.calls[0][0]).toBe(0);
  });

  it("keeps the RTT pane read-only alongside the UART panes", () => {
    // RTT is host-side observation; the component has no symmetric receive
    // path, so it must not sprout a Send box just because its
    // neighbours have one.
    openOn("pico");
    hookState.terminals.rtt.append("rtt says hi");
    render(<App />);

    expect(screen.getByLabelText("RTT output")).toHaveValue(
      "rtt says hi",
    );
    expect(
      screen.queryByLabelText("RTT Output (RX input)"),
    ).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "RTT" }));
    expect(screen.queryByRole("button", { name: "Send line" })).toBeNull();
  });
});

describe("workbench notices", () => {
  it("keeps a failed sample notice with a retry action alongside loaded firmware", () => {
    hookState.loaded = true;
    hookState.sampleError = "Could not load sample Blink: network error. current.elf is still loaded.";
    render(<App />);
    expect(screen.getByRole("alert")).toHaveTextContent(hookState.sampleError);
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  });

  it("uses alert for persistent worker errors and status for transient info", () => {
    hookState.error = "Worker stopped";
    hookState.warning = "File rejected";
    render(<App />);
    expect(screen.getByRole("alert")).toHaveTextContent("Worker stopped");
    expect(screen.getByRole("button", { name: "Dismiss error" })).toBeVisible();
    expect(screen.getByRole("status", { name: "" })).toHaveTextContent("File rejected");
    expect(screen.getByRole("button", { name: "Dismiss notice" })).toBeVisible();
  });
});

describe("App source and license links", () => {
  // Absolute, because `mimop serve` has no documentation of its own.
  it("links to the documentation on mimop.dev from the first screen and the settings", () => {
    render(<App />);
    document.querySelector("dialog")!.open = true;
    const links = screen.getAllByRole("link", { name: "Documentation" });
    expect(links).toHaveLength(2);
    for (const link of links) expect(link).toHaveAttribute("href", "https://mimop.dev/docs/");
  });

  // The deployed bundle ships third-party code (React, the Rust crates in
  // the wasm); their licenses require the notices to reach the user, and
  // MPL-2.0 requires telling them where the source is.
  it("links to the source repository", () => {
    render(<App />);
    document.querySelector("dialog")!.open = true;
    expect(
      screen.getByRole("link", { name: "Source" }).getAttribute("href"),
    ).toBe("https://github.com/sksat/mimop");
  });

  // Only builds that also write THIRD-PARTY-LICENSES.txt into dist/ (the
  // Pages workflow) set VITE_THIRD_PARTY_LICENSES; a plain `pnpm build`
  // must not show a link to a file it never produced.
  it("links to the third-party license notices when the build ships them", () => {
    vi.stubEnv("VITE_THIRD_PARTY_LICENSES", "1");
    try {
      render(<App />);
      document.querySelector("dialog")!.open = true;
      expect(
        screen.getByRole("link", { name: "Licenses" }).getAttribute("href"),
      ).toBe(`${import.meta.env.BASE_URL}THIRD-PARTY-LICENSES.txt`);
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("omits the license link when the build does not ship the notices", () => {
    vi.stubEnv("VITE_THIRD_PARTY_LICENSES", "");
    try {
      render(<App />);
      document.querySelector("dialog")!.open = true;
      expect(screen.queryByRole("link", { name: "Licenses" })).toBeNull();
    } finally {
      vi.unstubAllEnvs();
    }
  });
});

describe("incoming share links", () => {
  it("selects the linked board, loads the sample without running, and keeps the link", async () => {
    hookState.loadSampleById = vi.fn(async () => {
      hookState.loaded = true;
      return { id: "blink", title: "Blink", file: "blink.elf" };
    });
    history.replaceState(null, "", "/#v=1&board=pico2&sample=blink&speed=0.5");
    render(<App />);
    await waitFor(() => expect(boardButton()).toHaveAttribute("data-board", "pico2"));
    await waitFor(() => expect(hookState.loadSampleById).toHaveBeenCalledWith("blink"));
    expect(hookState.setTargetSpeed).toHaveBeenCalledWith(0.5);
    expect(screen.getByText(/Opened from a shared link/)).toHaveTextContent('sample "Blink"');
    expect(location.hash).toContain("sample=blink");
    expect(screen.getByRole("button", { name: "Run" })).toBeEnabled();
    expect(screen.queryByRole("button", { name: "Pause" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Run" }));
    expect(screen.queryByText(/Opened from a shared link/)).not.toBeInTheDocument();
  });
  it("keeps the saved board and empty state for an invalid link", async () => {
    localStorage.setItem("mimop:board", "arduino-uno");
    history.replaceState(null, "", "/#v=1&board=nope");
    render(<App />);
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent(/Unknown board/));
    expect(boardButton()).toHaveAttribute("data-board", "arduino-uno");
    openFirmware();
    expect(screen.getByRole("button", { name: "Open file…" })).toBeEnabled();
    expect(location.hash).toBe("");
    expect(screen.getByRole("alert")).toHaveTextContent("Could not open the shared link:");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss shared link notice" }));
    expect(screen.getByRole("button", { name: "Share" })).toHaveFocus();
  });
  it("applies an incoming link only once after switching away and back", async () => {
    hookState.loadSampleById = vi.fn(async () => {
      hookState.loaded = true;
      return { id: "blink", title: "Blink", file: "blink.elf" };
    });
    history.replaceState(null, "", "/#v=1&board=pico&sample=blink");
    render(<App />);
    await waitFor(() => expect(hookState.loadSampleById).toHaveBeenCalledOnce());
    expect(await screen.findByText(/Opened from a shared link/)).toBeVisible();
    chooseBoard("pico2");
    expect(boardButton()).toHaveAttribute("data-board", "pico2");
    chooseBoard("pico");
    expect(boardButton()).toHaveAttribute("data-board", "pico");
    expect(hookState.loadSampleById).toHaveBeenCalledOnce();
    expect(screen.queryByText(/Opened from a shared link/)).not.toBeInTheDocument();
  });
});


it("wires acknowledged board drive state into the recorded inputs", () => {
  openOn("pico");
  hookState.loaded = true;
  hookState.inputCaps = { gpioDriveLo: 1 << 3, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 0, ethernet: false, reset: true };
  hookState.recording = { status: "recording", truncated: false, driven: {}, analog: {}, ethernet: false, entries: [] };
  const { rerender } = render(<App />);
  fireEvent.click(screen.getAllByRole("button", { name: "GP3: released. Open inputs" })[0]);
  expect(screen.getByRole("dialog", { name: /GP3/ })).toBeVisible();
  fireEvent.click(screen.getByRole("switch", { name: "Drive high" }));
  expect(hookState.sendBoardInput).toHaveBeenCalledWith({ kind: "gpio", pin: 3, level: "high" });
  hookState.recording = { status: "recording", truncated: false, driven: { 3: "high" }, analog: {}, ethernet: false, entries: [{ tick: 1, action: { kind: "gpio", pin: 3, level: "high" } }] };
  rerender(<App />);
  expect(screen.getAllByRole("button", { name: "GP3: driven high. Open inputs" })[0].querySelector(".board-pin-badge")?.textContent).toBe("High");
  fireEvent.click(screen.getByText(/Recorded inputs \(1\)/));
  expect(screen.getByText("GP3 high")).toBeTruthy();
});

it("opens a recorded scenario at the paused tick without persisting the board draft", () => {
  openOn("pico");
  localStorage.setItem("mimop-scenario:pico", "saved draft");
  hookState.loaded = true;
  hookState.scenarioAvailable = true;
  hookState.tick = 4000;
  hookState.recording = { status: "recording", truncated: false, driven: {}, analog: {}, ethernet: false, entries: [{ tick: 1000, action: { kind: "gpio", pin: 3, level: "high" } }] };
  render(<App />);
  fireEvent.click(screen.getByText(/Recorded inputs \(1\)/));
  fireEvent.click(screen.getByRole("button", { name: "Open as scenario" }));
  expect(localStorage.getItem("mimop-scenario:pico")).toBe("saved draft");
  expect((screen.getByRole("textbox", { name: "Scenario source" }) as HTMLTextAreaElement).value).toContain("await at(4000n)");
});

it("starts open and respects a manual collapse across Reset", () => {
  openOn("pico");
  render(<App />);
  const terminal = screen.getByRole("button", { name: "Terminal", expanded: true });
  expect(terminal).toHaveAttribute("aria-expanded", "true");
  act(() => hookState.terminals.uart[1].append("a"));
  expect(terminal).toHaveAttribute("aria-expanded", "true");
  fireEvent.click(terminal);
  act(() => {
    hookState.terminals.reset(1);
    hookState.terminals.uart[0].append("b");
  });
  expect(terminal).toHaveAttribute("aria-expanded", "false");
});

it("waits for the Blink load before starting once and focusing Pause", () => {
  localStorage.clear();
  hookState.run.mockClear();
  const { rerender } = render(<App />);
  fireEvent.click(screen.getByRole("button", { name: "Run Blink" }));
  hookState.uiState = "loading";
  rerender(<App />);
  expect(hookState.run).not.toHaveBeenCalled();
  hookState.loaded = true;
  hookState.uiState = "ready";
  rerender(<App />);
  expect(hookState.run).toHaveBeenCalledOnce();
  hookState.uiState = "running";
  rerender(<App />);
  expect(screen.getByRole("button", { name: "Pause" })).toHaveFocus();
  expect(hookState.run).toHaveBeenCalledOnce();
});

it("uses decorative SVGs alongside the named controls", () => {
  openOn("pico");
  render(<App />);
  for (const name of ["Step", "Reset", "Share", "Settings", "Firmware"]) {
    const button = screen.getByRole("button", { name });
    expect(button.querySelector('svg[aria-hidden="true"]'), name).toBeInTheDocument();
  }
});

it("keeps the mimop heading accessible with an inline logo", () => {
  render(<App />);
  const logo = screen.getByRole("heading", { name: "mimop", level: 1 });
  expect(logo.querySelector("svg rect")).toBeInTheDocument();
  expect(logo.querySelector("svg path")).toBeInTheDocument();
});

function boardButton() {
  return screen.getByRole("button", { name: /^Board: / });
}

function chooseBoard(id: string) {
  fireEvent.click(boardButton());
  const option = screen.getByRole("option", { name: getBoardInfo(id as Board).displayName });
  fireEvent.click(option);
}

it("restores a manually zoomed drawing across workbench remounts", () => {
  openOn("pico");
  const width = vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(400);
  const height = vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(500);
  const client = vi.spyOn(Element.prototype, "clientWidth", "get").mockReturnValue(700);
  const clientHeight = vi.spyOn(Element.prototype, "clientHeight", "get").mockReturnValue(800);
  try {
    const { container } = render(<App />);
    const scale = () => container.querySelector(".board-scale")!.textContent;
    fireEvent.click(container.querySelector(".board-scale")!);
    fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    expect(scale()).toBe("125%");
    chooseBoard("nucleo-f411re");
    expect(scale()).not.toBe("125%");
    chooseBoard("pico");
    expect(scale()).toBe("125%");
  } finally {
    width.mockRestore();
    height.mockRestore();
    client.mockRestore();
    clientHeight.mockRestore();
  }
});

it("queues an early Run Blink once while keeping the toolbar inert", () => {
  localStorage.clear();
  hookState.wasmReady = false;
  hookState.loadSelectedSample.mockClear();
  const { rerender } = render(<App />);
  const blink = screen.getByRole("button", { name: "Run Blink" });
  expect(blink.closest("[inert]")).toBeNull();
  expect(boardButton().closest("[inert]")).not.toBeNull();
  fireEvent.click(blink);
  fireEvent.click(blink);
  expect(hookState.loadSelectedSample).not.toHaveBeenCalled();
  hookState.wasmReady = true;
  rerender(<App />);
  rerender(<App />);
  expect(hookState.loadSelectedSample).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ id: "rp2040-blink" }));
});
