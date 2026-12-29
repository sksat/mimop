import { act, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TerminalSession } from "../terminal/session";
import { Timeline } from "./Timeline";

it("groups UART bursts by virtual time and clears activity on reset", () => {
  vi.useFakeTimers();
  const terminals = new TerminalSession();
  const props = { terminals, sysClkHz: 1000, entries: [{ tick: 40, action: { kind: "reset" as const } }] };
  const { container, rerender } = render(<Timeline {...props} tick={100} />);
  expect(screen.getByText("100.00 ms")).toBeVisible();
  expect(container.querySelectorAll(".input-mark")).toHaveLength(1);
  act(() => {
    for (let i = 0; i < 1000; i++) terminals.uart[0].append("a");
    terminals.uart[1].append("b");
  });
  expect(container.querySelectorAll(".uart-mark")).toHaveLength(0);
  act(() => vi.advanceTimersToNextFrame());
  expect(container.querySelectorAll(".uart-mark")).toHaveLength(1);
  rerender(<Timeline {...props} tick={200} />);
  act(() => terminals.uart[0].append("next"));
  act(() => vi.advanceTimersToNextFrame());
  expect(container.querySelectorAll(".uart-mark")).toHaveLength(2);
  act(() => terminals.reset(1));
  act(() => vi.advanceTimersToNextFrame());
  vi.useRealTimers();
  expect(container.querySelectorAll(".uart-mark")).toHaveLength(0);
});
