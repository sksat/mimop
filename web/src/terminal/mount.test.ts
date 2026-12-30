import { fireEvent, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { mountTerminal } from "./mount";
import { TerminalPort } from "./session";

it("shows an idle cursor, fits the screen and sends only direct input", async () => {
  vi.stubGlobal("matchMedia", () => ({ addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue({ clearRect() {}, fillRect() {} } as unknown as CanvasRenderingContext2D);
  Object.defineProperty(document, "fonts", { configurable: true, value: { ready: Promise.resolve() } });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockReturnValue(230);
  vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(16);
  const host = document.createElement("div");
  host.style.cssText = "--term-size:12px;--font-mono:monospace;--term-bg:#15181d;--term-fg:#dfe3e8;width:588px;height:400px;";
  Object.defineProperties(host, { clientWidth: { value: 588 }, clientHeight: { value: 400 } });
  const style = document.createElement("style");
  style.textContent = ".xterm { padding: 0px; }";
  document.body.append(style, host);
  const send = vi.fn();
  const size = vi.fn();
  const port = new TerminalPort();
  const term = mountTerminal(host, port, "UART0", send, size);
  try {
    await waitFor(() => expect(host.querySelector(".xterm-cursor")).toBeTruthy());
    expect(size).toHaveBeenCalledWith("80 × 24");
    const input = host.querySelector("textarea")!;
    const key = (key: string, keyCode: number, ctrlKey = false) =>
      fireEvent.keyDown(input, { key, keyCode, ctrlKey });
    expect(key("Tab", 9)).toBe(true);
    key("m", 77, true);
    key("Tab", 9);
    key("m", 77, true);
    key("Enter", 13);
    key("Backspace", 8);
    key("ArrowUp", 38);
    expect(send.mock.calls.map(([data]) => new TextDecoder().decode(data))).toEqual(["\t", "\r", "\x7f", "\x1b[A"]);
    port.append("OK\x1b[6n");
    await waitFor(() => expect(host.querySelector(".xterm-rows")).toHaveTextContent("OK"));
    expect(send).toHaveBeenCalledTimes(4);
    fireEvent.paste(input, { clipboardData: { getData: () => "貼付\n" } });
    fireEvent.compositionStart(input);
    input.value = "日本語";
    fireEvent.compositionUpdate(input, { data: input.value });
    fireEvent.compositionEnd(input, { data: input.value });
    await waitFor(() => expect(send).toHaveBeenCalledTimes(6));
    expect(send.mock.calls.slice(4).map(([data]) => new TextDecoder().decode(data))).toEqual(["貼付\r", "日本語"]);
  } finally {
    term.dispose();
    host.remove();
    style.remove();
    Reflect.deleteProperty(document, "fonts");
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  }
});
