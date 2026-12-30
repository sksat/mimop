import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { PinBadge } from "./PinBadge";

it.each([
  [1, "0.001 V"],
  [1234, "1.234 V"],
  [0, "0 V"],
])("shows %i mV as %s", (millivolts, expected) => {
  const { container } = render(<svg><PinBadge millivolts={millivolts} side="left" height={12} x={0} y={0} /></svg>);
  expect(container.querySelector(".board-adc-badge")?.textContent).toBe(expected);
});
