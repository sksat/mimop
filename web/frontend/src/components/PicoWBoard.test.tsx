import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { PicoWBoard } from "./PicoWBoard";

// Mock the SVG raw imports
vi.mock("../assets/board-rp-pico-w.svg?raw", () => ({
  default:
    '<svg viewBox="0 0 720 1000"><circle class="cls-20" cx="252" cy="120" r="5" fill="#56b039"/><text class="wifi-label">CYW43439</text></svg>',
}));

describe("PicoWBoard", () => {
  it("renders the board SVG", () => {
    const { container } = render(<PicoWBoard ledOn={false} />);
    const svgContainer = container.querySelector(".pico-board-svg");
    expect(svgContainer).not.toBeNull();
    expect(svgContainer?.querySelector("svg")).not.toBeNull();
  });

  it("shows WL_GPIO0 LED label instead of GPIO25", () => {
    render(<PicoWBoard ledOn={false} />);
    expect(screen.getByText("WL_GPIO0 LED:")).toBeInTheDocument();
    expect(screen.queryByText("GPIO25 LED:")).not.toBeInTheDocument();
  });

  it("shows LED status OFF when ledOn=false", () => {
    render(<PicoWBoard ledOn={false} />);
    expect(screen.getByText("OFF")).toBeInTheDocument();
  });

  it("shows LED status ON when ledOn=true", () => {
    render(<PicoWBoard ledOn={true} />);
    expect(screen.getByText("ON")).toBeInTheDocument();
  });

  it("does not show LED status when ledOn is undefined", () => {
    render(<PicoWBoard ledOn={undefined} />);
    expect(screen.queryByText("ON")).not.toBeInTheDocument();
    expect(screen.queryByText("OFF")).not.toBeInTheDocument();
  });

  it("applies LED glow effect when ledOn=true", () => {
    const { container } = render(<PicoWBoard ledOn={true} />);
    const ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement).not.toBeNull();
    // jsdom normalizes hex to rgb
    expect(ledElement.style.fill).toMatch(/^(#66ff99|rgb\(102, 255, 153\))$/);
    expect(ledElement.style.filter).toContain("drop-shadow");
  });

  it("shows WiFi badge", () => {
    render(<PicoWBoard ledOn={false} />);
    expect(screen.getByText(/CYW43439/)).toBeInTheDocument();
  });

  it("WiFi badge stays visible when labels toggled off", () => {
    render(<PicoWBoard ledOn={false} />);
    expect(screen.getByText(/CYW43439/)).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: /hide pin labels/i }),
    );
    expect(screen.getByText(/CYW43439/)).toBeInTheDocument();
  });

  it("renders same pin labels as Pico (identical header)", () => {
    render(<PicoWBoard ledOn={false} />);
    expect(screen.getByText("GP0")).toBeInTheDocument();
    expect(screen.getByText("GP15")).toBeInTheDocument();
    expect(screen.getByText("VBUS")).toBeInTheDocument();
    expect(screen.getByText("GP16")).toBeInTheDocument();
    // Pico W SWD through-holes are internal (between RP2040 and CYW43439),
    // not on the board edge — not rendered in bottomPins
    expect(screen.queryByText("SWCLK")).not.toBeInTheDocument();
  });
});
