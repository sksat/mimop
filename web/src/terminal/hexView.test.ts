import { expect, it, vi } from "vitest";
import { mountHex } from "./hexView";
import { TerminalPort } from "./session";

it("follows the tail until scrolling up and preserves the row as the ring wraps", () => {
  vi.useFakeTimers();
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  const port = new TerminalPort(80);
  port.append("x".repeat(80));
  const host = document.createElement("div");
  Object.defineProperties(host, {
    clientHeight: { value: 32 },
    scrollHeight: { get: () => parseFloat((host.firstElementChild as HTMLElement).style.height) },
  });
  const view = mountHex(host, port);
  try {
    expect(host).toHaveTextContent("00000048");
    host.scrollTop = 64;
    host.dispatchEvent(new Event("scroll"));
    vi.advanceTimersToNextFrame();
    expect(host.textContent).toMatch(/^00000020/);
    port.append("12345678");
    vi.advanceTimersToNextFrame();
    expect(host.scrollTop).toBe(48);
    expect(host.textContent).toMatch(/^00000020/);
    host.scrollTop = 128;
    host.dispatchEvent(new Event("scroll"));
    port.append("ABC");
    vi.advanceTimersToNextFrame();
    expect(host).toHaveTextContent("00000058 41 42 43");
  } finally {
    view.dispose();
    vi.useRealTimers();
    vi.unstubAllGlobals();
  }
});
