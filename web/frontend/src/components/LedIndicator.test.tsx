import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { LedIndicator } from "./LedIndicator";

describe("LedIndicator", () => {
  it("returns null when on is undefined", () => {
    const { container } = render(<LedIndicator on={undefined} />);
    expect(container.firstChild).toBeNull();
  });

  it("shows ON when on=true", () => {
    render(<LedIndicator on={true} />);
    expect(screen.getByText("ON")).toBeInTheDocument();
  });

  it("shows OFF when on=false", () => {
    render(<LedIndicator on={false} />);
    expect(screen.getByText("OFF")).toBeInTheDocument();
  });

  it("green indicator when on", () => {
    const { container } = render(<LedIndicator on={true} />);
    // The indicator circle is the div with border-radius 50%
    const indicator = container.querySelector(
      'div[style*="border-radius: 50%"]',
    ) as HTMLElement;
    expect(indicator).not.toBeNull();
    expect(indicator.style.backgroundColor).toBe("rgb(0, 255, 0)");
  });

  it("gray indicator when off", () => {
    const { container } = render(<LedIndicator on={false} />);
    const indicator = container.querySelector(
      'div[style*="border-radius: 50%"]',
    ) as HTMLElement;
    expect(indicator).not.toBeNull();
    expect(indicator.style.backgroundColor).toBe("rgb(51, 51, 51)");
  });
});
