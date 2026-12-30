import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { XiaoBoard } from "./Xiao";
import { EMPTY_INPUT_CAPABILITIES } from "../../recording/types";

it("shows an applied analog level at D0/A0", () => {
  const input = { enabled: true, driven: new Map(), analogByPin: new Map([[26, 750]]), onDrive: () => {},
    caps: { ...EMPTY_INPUT_CAPABILITIES, adcChannels: 1 } };
  const { container } = render(<XiaoBoard ledOn={false} ledRgb={undefined} input={input} />);
  expect(container.querySelector('[data-pin-label="D0/A0"] .board-adc-badge')?.textContent).toBe("0.75 V");
});

describe("XiaoBoard", () => {
  it("renders the board with pin labels", () => {
    render(<XiaoBoard ledOn={undefined} ledRgb={undefined} />);
    expect(screen.getByText("D0/A0")).toBeInTheDocument();
    expect(screen.getByText("D10/MOSI")).toBeInTheDocument();
    expect(screen.getAllByText("3V3").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("GND").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("5V").length).toBeGreaterThanOrEqual(1);
  });

  it("renders hide pinout button", () => {
    render(<XiaoBoard ledOn={undefined} ledRgb={undefined} />);
    expect(screen.getByText("Hide Pinout")).toBeInTheDocument();
  });

  it("shows RGB LED indicators when ledRgb is provided", () => {
    render(
      <XiaoBoard
        ledOn={undefined}
        ledRgb={{ r: true, g: false, b: true }}
      />,
    );
    // SVG silkscreen also has "R" and "B" labels, so use getAllByText
    expect(screen.getAllByText("R").length).toBeGreaterThanOrEqual(2); // SVG + indicator
    expect(screen.getAllByText("B").length).toBeGreaterThanOrEqual(2);
    // Check that the indicator spans exist with correct class
    const indicators = document.querySelectorAll(".xiao-led-indicator");
    expect(indicators.length).toBe(3);
  });

  it("does not show RGB indicators when ledRgb is undefined", () => {
    render(<XiaoBoard ledOn={undefined} ledRgb={undefined} />);
    const indicators = document.querySelectorAll(".xiao-led-indicator");
    expect(indicators.length).toBe(0);
  });
});
