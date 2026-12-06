import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { MomentaryButton } from "./MomentaryButton";

it("presses once while held and releases on pointer leave, key up, blur, and disable", () => {
  const onButton = vi.fn();
  const { rerender } = render(<MomentaryButton name="B1" enabled onButton={onButton} />);
  const button = screen.getByRole("button", { name: "B1" });
  fireEvent.pointerDown(button);
  fireEvent.pointerDown(button);
  fireEvent.pointerLeave(button);
  fireEvent.keyDown(button, { key: " " });
  fireEvent.keyUp(button, { key: " " });
  fireEvent.keyDown(button, { key: "Enter" });
  fireEvent.blur(button);
  fireEvent.pointerDown(button);
  rerender(<MomentaryButton name="B1" enabled={false} onButton={onButton} />);
  expect(onButton.mock.calls).toEqual([
    ["B1", true], ["B1", false], ["B1", true], ["B1", false],
    ["B1", true], ["B1", false], ["B1", true], ["B1", false],
  ]);
});
