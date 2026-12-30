import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { BoardArea } from "../../workbench/BoardArea";
import type { Board } from "../../wasm";

function setup(board: Board) {
  const input = {
    enabled: true, driven: new Map(), onButton: vi.fn(), onReset: vi.fn(), onDrive: vi.fn(),
    caps: { buttons: ["B1"], ethernet: false, reset: true, gpioDriveLo: 0, gpioDriveHi: 0, adcChannels: 0, uartPorts: 1 },
  };
  const view = () => <BoardArea board={board} input={{ ...input, disabledReason: "Locked" }} componentStatus={[]} specs={[]} ledOn={false} ledRgb={undefined} gpio={undefined} />;
  const { rerender } = render(view());
  return { input, update: () => rerender(view()) };
}

it.each(["nucleo-f411re", "nucleo-h743zi2", "xiao-rp2040", "blue-pill", "arduino-uno"] as const)(
  "%s exposes RESET on the drawing only while supported", board => {
    const { input, update } = setup(board);
    const button = screen.getByRole("button", { name: "RESET" });
    expect(button.closest("svg")).not.toBeNull();
    expect(button.querySelector(".switch-target")).toHaveAttribute("vector-effect", "non-scaling-stroke");
    expect(button.tabIndex).toBe(0);
    fireEvent.click(button);
    fireEvent.keyDown(button, { key: " " });
    fireEvent.keyDown(button, { key: " ", repeat: true });
    fireEvent.keyUp(button, { key: " " });
    fireEvent.keyDown(button, { key: "Enter" });
    fireEvent.keyUp(button, { key: "Enter" });
    expect(input.onReset).toHaveBeenCalledTimes(3);
    input.enabled = false;
    update();
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button.querySelector("title")).toHaveTextContent("Locked");
    fireEvent.click(button);
    expect(input.onReset).toHaveBeenCalledTimes(3);
    input.caps.reset = false;
    update();
    expect(screen.queryByRole("button", { name: "RESET" })).toBeNull();
  },
);

it.each(["nucleo-f411re", "nucleo-g071rb", "nucleo-h743zi2"] as const)(
  "%s releases the drawn B1 on leave, cancellation and capability loss", board => {
    const { input, update } = setup(board);
    const button = screen.getByRole("button", { name: "B1 (user button)" });
    expect(button.closest("svg")).not.toBeNull();
    expect(button.querySelector(".switch-target")).toHaveAttribute("vector-effect", "non-scaling-stroke");
    fireEvent.pointerDown(button);
    fireEvent.pointerLeave(button);
    fireEvent.pointerDown(button);
    fireEvent.pointerCancel(button);
    fireEvent.keyDown(button, { key: " " });
    input.caps.buttons = [];
    update();
    expect(input.onButton.mock.calls).toEqual([
      ["B1", true], ["B1", false], ["B1", true], ["B1", false], ["B1", true], ["B1", false],
    ]);
  },
);
