import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { StatusBar } from "./StatusBar";

const defaultProps = {
  board: "pico",
  halted: false,
  haltReason: undefined,
  running: false,
  error: null,
};

describe("StatusBar", () => {
  it("shows board name", () => {
    render(<StatusBar {...defaultProps} board="seeeduino-xiao-rp2040" />);
    expect(
      screen.getByText("Board: seeeduino-xiao-rp2040"),
    ).toBeInTheDocument();
  });

  it("shows Running when running", () => {
    render(<StatusBar {...defaultProps} running={true} />);
    expect(screen.getByText("Running")).toBeInTheDocument();
  });

  it("shows Paused when not running and not halted", () => {
    render(<StatusBar {...defaultProps} running={false} halted={false} />);
    expect(screen.getByText("Paused")).toBeInTheDocument();
  });

  it("shows Halted when halted without reason", () => {
    render(<StatusBar {...defaultProps} halted={true} />);
    expect(screen.getByText("Halted")).toBeInTheDocument();
  });

  it("shows Halted with reason when halted", () => {
    render(
      <StatusBar {...defaultProps} halted={true} haltReason="breakpoint" />,
    );
    expect(screen.getByText("Halted: breakpoint")).toBeInTheDocument();
  });

  it("shows error when error is set", () => {
    render(<StatusBar {...defaultProps} error="something went wrong" />);
    expect(
      screen.getByText("Error: something went wrong"),
    ).toBeInTheDocument();
  });

  it("error takes priority over other states", () => {
    render(
      <StatusBar
        {...defaultProps}
        running={true}
        halted={true}
        haltReason="breakpoint"
        error="fatal error"
      />,
    );
    expect(screen.getByText("Error: fatal error")).toBeInTheDocument();
    expect(screen.queryByText("Running")).not.toBeInTheDocument();
    expect(screen.queryByText(/Halted/)).not.toBeInTheDocument();
  });
});
