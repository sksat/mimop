import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";
import { fireEvent, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { XiaoRp2350Board } from "./XiaoRp2350";
import { pinLabel } from "./pinLabel";
import { BOARD_MEMORY } from "../../memory/regions";

it("connects the XIAO CH32X035 header and LED", () => {
  const { container } = render(<XiaoRp2350Board ch32 ledOn />);
  expect(container.querySelectorAll('use[href="#pad"]')).toHaveLength(14);
  expect(container.querySelector(".xiao-user-led")).toHaveStyle({ fill: "#60ff88" });
  for (const [pin, label] of [[3, "D3/A3"], [51, "D4/SDA"], [26, "D6/TX"], [27, "D7/RX"], [7, "D10/MOSI"]] as const) {
    expect(pinLabel("xiao-ch32x035", pin)).toBe(label);
  }
  expect(BOARD_MEMORY["xiao-ch32x035"].map(region => region.size)).toEqual([62 * 1024, 20 * 1024]);
});

it("presses and releases R and B on the drawing", () => {
  const onButton = vi.fn();
  const input = {
    enabled: true, driven: new Map(), onDrive: vi.fn(), onButton,
    caps: { ...EMPTY_INPUT_CAPABILITIES, buttons: ["R", "B"] },
  };
  const { getByRole } = render(<XiaoRp2350Board ch32 ledOn={false} input={input} />);
  for (const name of ["R", "B"]) {
    const button = getByRole("button", { name });
    fireEvent.keyDown(button, { key: "Enter" });
    fireEvent.keyUp(button, { key: "Enter" });
    expect(onButton.mock.calls.splice(0)).toEqual([[name, true], [name, false]]);
  }
});
