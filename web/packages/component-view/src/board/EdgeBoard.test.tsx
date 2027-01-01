import { fireEvent, render } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { EdgeBoard } from "./EdgeBoard";

it("shows each dongle LED and mixes LD2's three channels", () => {
  const { container, getByText } = render(
    <EdgeBoard id="nrf52840-dongle" ledMask={0b1011} />,
  );

  expect(container.querySelector('[data-led="0"]')).not.toBeNull();
  expect(container.querySelector('[data-led="rgb"]')?.getAttribute("data-rgb")).toBe("255,0,255");
  expect(getByText("LD1 green:").parentElement?.textContent).toContain("ON");
  expect(getByText("LD2 red:").parentElement?.textContent).toContain("ON");
  expect(getByText("LD2 green:").parentElement?.textContent).toContain("OFF");
  expect(getByText("LD2 blue:").parentElement?.textContent).toContain("ON");
});

it("keeps Nano's single LED indicator and routes dongle buttons by keyboard", () => {
  const input = {
    enabled: true,
    driven: new Map(),
    buttons: ["SW1"],
    onButton: vi.fn(),
    onReset: vi.fn(),
  };
  const { container } = render(
    <EdgeBoard id="arduino-nano" ledOn={true} />,
  );
  expect(container.querySelector('[data-led="0"]')).not.toBeNull();

  const dongle = render(<EdgeBoard id="nrf52840-dongle" ledMask={0} input={input} />);
  const sw1 = dongle.getByRole("button", { name: "SW1" });
  fireEvent.keyDown(sw1, { key: "Enter" });
  fireEvent.keyUp(sw1, { key: "Enter" });
  fireEvent.click(dongle.getByRole("button", { name: "RESET" }));
  expect(input.onButton.mock.calls).toEqual([["SW1", true], ["SW1", false]]);
  expect(input.onReset).toHaveBeenCalledOnce();
});
