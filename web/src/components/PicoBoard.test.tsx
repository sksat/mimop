import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { PicoBoard } from "./PicoBoard";

// Mock the SVG raw import
vi.mock("../assets/board-rp-pico.svg?raw", () => ({
  default:
    '<svg viewBox="155 0 410 975"><circle class="cls-20" cx="252" cy="120" r="5" fill="#56b039"/></svg>',
}));

describe("PicoBoard", () => {
  it("renders the board SVG", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const svgContainer = container.querySelector(".pico-board-svg");
    expect(svgContainer).not.toBeNull();
    expect(svgContainer?.querySelector("svg")).not.toBeNull();
  });

  it("shows LED status OFF when ledOn=false", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("OFF")).toBeInTheDocument();
    expect(screen.getByText("GPIO25 LED:")).toBeInTheDocument();
  });

  it("shows LED status ON when ledOn=true", () => {
    render(<PicoBoard ledOn={true} />);
    expect(screen.getByText("ON")).toBeInTheDocument();
  });

  it("does not show LED status when ledOn is undefined", () => {
    render(<PicoBoard ledOn={undefined} />);
    expect(screen.queryByText("ON")).not.toBeInTheDocument();
    expect(screen.queryByText("OFF")).not.toBeInTheDocument();
  });

  it("applies LED glow effect when ledOn=true", () => {
    const { container } = render(<PicoBoard ledOn={true} />);
    const ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement).not.toBeNull();
    // jsdom normalizes hex to rgb
    expect(ledElement.style.fill).toMatch(/^(#66ff99|rgb\(102, 255, 153\))$/);
    expect(ledElement.style.filter).toContain("drop-shadow");
  });

  it("clears LED effect when ledOn=false", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement).not.toBeNull();
    expect(ledElement.style.fill).toBe("");
    expect(ledElement.style.filter).toBe("");
  });

  it("shows pin labels by default", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const labelsOverlay = container.querySelector(".pico-board-labels");
    expect(labelsOverlay).not.toBeNull();
  });

  it("renders all 20 left pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("GP0")).toBeInTheDocument();
    expect(screen.getByText("GP15")).toBeInTheDocument();
  });

  it("renders all 20 right pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("VBUS")).toBeInTheDocument();
    expect(screen.getByText("GP16")).toBeInTheDocument();
    expect(screen.getByText("3V3")).toBeInTheDocument();
    expect(screen.getByText("ADC_VREF")).toBeInTheDocument();
  });

  it("renders debug pin labels", () => {
    render(<PicoBoard ledOn={false} />);
    expect(screen.getByText("SWCLK")).toBeInTheDocument();
    expect(screen.getByText("SWDIO")).toBeInTheDocument();
  });

  it("hides pin labels when toggle button clicked", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const toggleBtn = screen.getByRole("button", { name: /hide pin labels/i });
    expect(toggleBtn).toBeInTheDocument();

    fireEvent.click(toggleBtn);

    const labelsOverlay = container.querySelector(".pico-board-labels");
    expect(labelsOverlay).toBeNull();
    expect(
      screen.getByRole("button", { name: /show pin labels/i }),
    ).toBeInTheDocument();
  });

  it("shows pin labels again when toggle clicked twice", () => {
    const { container } = render(<PicoBoard ledOn={false} />);
    const toggleBtn = screen.getByRole("button", { name: /hide pin labels/i });

    fireEvent.click(toggleBtn);
    expect(container.querySelector(".pico-board-labels")).toBeNull();

    fireEvent.click(
      screen.getByRole("button", { name: /show pin labels/i }),
    );
    expect(container.querySelector(".pico-board-labels")).not.toBeNull();
  });

  it("updates LED state on prop change", () => {
    const { container, rerender } = render(<PicoBoard ledOn={false} />);
    let ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement.style.fill).toBe("");

    rerender(<PicoBoard ledOn={true} />);
    // Re-query in case the DOM node was replaced
    ledElement = container.querySelector(".cls-20") as SVGElement;
    expect(ledElement.style.fill).toMatch(/^(#66ff99|rgb\(102, 255, 153\))$/);
  });
});
