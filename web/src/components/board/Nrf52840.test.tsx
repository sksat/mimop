import { fireEvent, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";
import { NrfDk, XiaoNrf } from "./Nrf52840";
import { headers, xiaoPins } from "./nrfPins";
import { pinLabel } from "./pinLabel";

it("matches Zephyr nrf52840dk_nrf52840.dts arduino_header gpio-map in A0–5, D0–15 order", () => {
  const entries = headers.flatMap(h => h.pins);
  expect(Array.from({length: 22}, (_, i) => entries.find(p => p.arduino === (i < 6 ? "A"+i : "D"+(i-6)))?.gpio))
    .toEqual([3,4,28,29,30,31,33,34,35,36,37,38,39,40,42,43,44,45,46,47,26,27]);
  expect([...xiaoPins.leftPins, ...xiaoPins.rightPins.slice(3).reverse()].map(p => p.gpio))
    .toEqual([2,3,28,29,4,5,43,44,45,46,47]);
  expect(pinLabel("xiao-nrf52840",47)).toBe("P1.15");
  expect(pinLabel("nrf52840-dk",13)).toBe("P0.13");
});

it("routes the four momentary buttons, reset and upper GPIO bank", () => {
  const buttons = ["B1","B2","B3","B4"];
  const input = {enabled:true, driven:new Map(), onDrive:vi.fn(), onOpen:vi.fn(), onButton:vi.fn(), onReset:vi.fn(),
    caps:{...EMPTY_INPUT_CAPABILITIES, buttons, reset:true, gpioDriveHi:65535}};
  const {container, rerender, getByRole} = render(<NrfDk input={input} ledMask={8} />);
  for (const name of buttons) {
    const button = getByRole("button",{name:new RegExp("^"+name)});
    fireEvent.keyDown(button,{key:"Enter"});
    fireEvent.keyUp(button,{key:"Enter"});
    expect(input.onButton.mock.calls.splice(0)).toEqual([[name,true],[name,false]]);
  }
  fireEvent.click(getByRole("button",{name:"RESET"}));
  rerender(<XiaoNrf input={input} ledRgb={{r:true,g:false,b:true}} />);
  fireEvent.click(getByRole("button",{name:"RESET"}));
  expect(input.onReset).toHaveBeenCalledTimes(2);
  fireEvent.click(container.querySelector('[data-gpio="47"]')!);
  expect(input.onOpen.mock.calls[0][0]).toBe(47);
});

it("targets only the side socket on a USB-capable DK", () => {
  const input = { enabled:true, driven:new Map(), onDrive:vi.fn(), onUsbCable:vi.fn(),
    caps:{...EMPTY_INPUT_CAPABILITIES,usb:true} };
  const { getByRole } = render(<NrfDk input={input} />);
  expect(getByRole("button", {name:"Connect USB"}).getAttribute("transform")).toContain("rotate(-90)");
});
