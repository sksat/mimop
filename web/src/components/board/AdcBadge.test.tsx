import { render } from "@testing-library/react";
import { expect, it } from "vitest";
import { AdcBadge } from "./AdcBadge";

it.each([
  [1, "0.001V"],
  [1234, "1.234V"],
  [0, "0.000V"],
])("shows %i mV as %s", (millivolts, expected) => {
  const { container } = render(<svg><AdcBadge millivolts={millivolts} x={0} y={0} /></svg>);
  expect(container.querySelector(".board-adc-badge")?.textContent).toBe(expected);
});
