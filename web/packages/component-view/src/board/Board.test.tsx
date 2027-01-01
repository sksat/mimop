import { render, fireEvent } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Board, boards, BoardPicture } from "../index";

it("only activates selected pins", () => {
  const onPin = vi.fn();
  const { container } = render(<Board id="pico" input={{ enabled: true, onPin, pins: new Set([2]) }} />);
  expect(container.querySelector('[data-gpio="1"]')).toBeNull();
  fireEvent.click(container.querySelector('[data-gpio="2"]')!);
  expect(onPin).toHaveBeenCalledWith(2, expect.stringContaining("GP2"), expect.anything());
});

it.each(boards)("has a thumbnail for $id", ({ id }) => {
  const { container } = render(<BoardPicture id={id} />);
  expect(container.querySelector("img")?.getAttribute("src")).toBeTruthy();
});

it("keeps workbench helpers out of the published API", async () => {
  const api = await import("../index");
  expect(Object.keys(api).sort()).toEqual([
    "Board", "BoardPicture", "Display", "Joystick", "Led", "PixelStrip", "PushButton", "boards", "headerPins", "outline", "parseBoardView", "pinLabel",
  ]);
});
