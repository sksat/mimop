import { render, fireEvent } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import { Parts } from "./Parts";
it("releases keys and simultaneous pointers on cancel, blur and pause", () => {
  const onDrive = vi.fn();
  const props = {
    input: { onDrive, driven: new Map(), enabled: true },
    canvas: { current: null },
    config: {
      devices: ["joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A"],
      controlPins: { GP3: 3, GP4: 4, GP2: 2, GP5: 5, GP6: 6 },
    },
  };
  const v = render(<Parts {...props} running />);
  const area = v.getByRole("group", { name: "Connected parts" });
  area.focus();
  fireEvent.keyDown(area, { key: "ArrowUp" });
  fireEvent.keyUp(window, { key: "ArrowUp" });
  const button = v.getByLabelText("A press");
  fireEvent.pointerDown(button, { pointerId: 1 });
  fireEvent.pointerDown(v.getByLabelText("A left"), { pointerId: 2 });
  fireEvent.pointerCancel(button, { pointerId: 1 });
  fireEvent.blur(window);
  fireEvent.keyDown(area, { key: "ArrowDown" });
  v.rerender(<Parts {...props} running={false} />);
  expect(onDrive.mock.calls).toEqual([
    [3, "low"],
    [3, "release"],
    [6, "low"],
    [2, "low"],
    [6, "release"],
    [2, "release"],
    [4, "low"],
    [4, "release"],
  ]);
});
