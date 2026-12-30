import { it, expect, vi } from "vitest";
import type { KeyboardEvent } from "react";
import { pinButtonProps } from "./pinInput";

it("opens once on activation without driving, and ignores unsupported pins", () => {
  const input = { enabled: true, driven: new Map(), onDrive: vi.fn(), onOpen: vi.fn() };
  expect(pinButtonProps(input, undefined, "GND")).toEqual({});
  const props = pinButtonProps(input, 2, "GP2");
  const key = (repeat: boolean) => props.onKeyDown?.({ key: "Enter", repeat, preventDefault: vi.fn() } as unknown as KeyboardEvent<SVGGElement>);
  key(false);
  key(true);
  input.enabled = false;
  key(false);
  expect(input.onOpen).toHaveBeenCalledOnce();
  expect(input.onDrive).not.toHaveBeenCalled();
});
