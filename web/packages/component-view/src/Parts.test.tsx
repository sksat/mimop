import { render, fireEvent } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { Display, Joystick, Led, PushButton } from "./index";

it("keeps the display canvas and reports control edges", () => {
  const canvas = { current: null };
  const onChange = vi.fn();
  const parts = (on: boolean) => <>
    <Display ref={canvas} on={on} />
    <Led name="D" on={on} />
    <Joystick name="A" onChange={onChange} />
    <PushButton name="B" onChange={onChange} />
  </>;
  const view = render(parts(false));
  const screen = view.getByLabelText("ST7789");
  expect(canvas.current).toBe(screen);
  view.rerender(parts(true));
  expect(canvas.current).toBe(screen);
  expect(view.getByLabelText("D LED")).toHaveTextContent("on");
  for (const label of ["A left", "B pin"]) {
    const button = view.getByLabelText(label);
    fireEvent.pointerDown(button);
    fireEvent.pointerCancel(button);
    fireEvent.lostPointerCapture(button);
  }
  expect(onChange.mock.calls.map(call => call.slice(0, 2))).toEqual([
    ["left", true], ["left", false], ["pin", true], ["pin", false],
  ]);
});
