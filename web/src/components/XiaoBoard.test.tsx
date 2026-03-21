import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { XiaoBoard } from "./XiaoBoard";

describe("XiaoBoard", () => {
  it("renders the board with pin labels", () => {
    render(<XiaoBoard ledOn={undefined} />);
    expect(screen.getByText("D0/A0")).toBeInTheDocument();
    expect(screen.getByText("D10/MOSI")).toBeInTheDocument();
    expect(screen.getAllByText("3V3").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("GND").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("5V").length).toBeGreaterThanOrEqual(1);
  });

  it("renders hide pinout button", () => {
    render(<XiaoBoard ledOn={undefined} />);
    expect(screen.getByText("Hide Pinout")).toBeInTheDocument();
  });

  it("does not show LED status when ledOn is undefined", () => {
    render(<XiaoBoard ledOn={undefined} />);
    expect(screen.queryByText("LED:")).not.toBeInTheDocument();
  });
});
