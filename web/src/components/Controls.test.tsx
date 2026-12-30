import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { Controls } from "./Controls";
import type { SpeedTarget } from "../session/protocol";

const defaultProps = {
  running: false,
  loaded: true,
  halted: false,
  tick: 0,
  sysClkHz: 125_000_000,
  speed: undefined as number | undefined,
  targetSpeed: "unlimited" as SpeedTarget,
  onRun: vi.fn(),
  onPause: vi.fn(),
  onStep: vi.fn(),
  onReset: vi.fn(),
  onSetTargetSpeed: vi.fn(),
};

describe("Controls", () => {
  it("blocks ordinary controls during a scenario while keeping speed available", () => {
    const onReset = vi.fn();
    render(<Controls {...defaultProps} scenarioRunning onReset={onReset} />);
    expect(screen.getByRole("button", { name: "Run" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Step" })).toBeDisabled();
    fireEvent.click(screen.getByRole("button", { name: "Reset" }));
    expect(onReset).not.toHaveBeenCalled();
    expect(screen.getByRole("combobox", { name: "Speed" })).toBeEnabled();
  });
  it("disables Run and Step while a replacement firmware is loading", () => {
    // The old firmware is still loaded, but a run started now would be
    // stopped by the pending load a moment later.
    render(<Controls {...defaultProps} loadInProgress />);
    expect(screen.getByRole("button", { name: "Run" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Step" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Run" })).toHaveAttribute(
      "aria-describedby",
      "run-step-hint",
    );
  });

  it("enables Reset for loaded firmware, including running and halted", () => {
    const onReset = vi.fn();
    const { rerender } = render(
      <Controls {...defaultProps} loaded={false} onReset={onReset} />,
    );
    const reset = screen.getByRole("button", { name: "Reset" });
    expect(reset).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(reset);
    expect(onReset).not.toHaveBeenCalled();
    rerender(<Controls {...defaultProps} running halted onReset={onReset} />);
    fireEvent.click(screen.getByRole("button", { name: "Reset" }));
    expect(onReset).toHaveBeenCalledOnce();
  });
  it("keeps focus on Reset through a pending reload", () => {
    const onReset = vi.fn();
    const { rerender } = render(<Controls {...defaultProps} onReset={onReset} />);
    const reset = screen.getByRole("button", { name: "Reset" });
    reset.focus();
    fireEvent.click(reset);
    rerender(<Controls {...defaultProps} loaded={false} loadInProgress onReset={onReset} />);
    expect(reset).toHaveFocus();
    fireEvent.click(reset);
    expect(onReset).toHaveBeenCalledOnce();
    rerender(<Controls {...defaultProps} onReset={onReset} />);
    expect(reset).toHaveFocus();
  });
  it("shows Run button when not running", () => {
    render(<Controls {...defaultProps} running={false} />);
    expect(screen.getByText("Run")).toBeInTheDocument();
    expect(screen.queryByText("Pause")).not.toBeInTheDocument();
  });

  it("shows Pause button when running", () => {
    render(<Controls {...defaultProps} running={true} />);
    expect(screen.getByText("Pause")).toBeInTheDocument();
    expect(screen.queryByText("Run")).not.toBeInTheDocument();
  });

  it("Run button disabled when not loaded", () => {
    render(<Controls {...defaultProps} loaded={false} />);
    expect(screen.getByText("Run")).toBeDisabled();
    expect(screen.getByText("Run")).toHaveAttribute("aria-describedby", "run-step-hint");
    expect(screen.getByText("Load firmware to enable Run and Step")).toBeVisible();
  });

  it("Run button disabled when halted", () => {
    render(<Controls {...defaultProps} halted={true} />);
    expect(screen.getByText("Run")).toBeDisabled();
  });

  it("Run button enabled when loaded and not halted", () => {
    render(<Controls {...defaultProps} loaded={true} halted={false} />);
    expect(screen.getByText("Run")).toBeEnabled();
  });

  it("Step button disabled when running", () => {
    render(<Controls {...defaultProps} running={true} />);
    expect(screen.getByText("Step")).toBeDisabled();
  });

  it("Step button disabled when halted", () => {
    render(<Controls {...defaultProps} halted={true} />);
    expect(screen.getByText("Step")).toBeDisabled();
  });

  it("Step button disabled when not loaded", () => {
    render(<Controls {...defaultProps} loaded={false} />);
    expect(screen.getByText("Step")).toBeDisabled();
  });

  it("Step button enabled when loaded, not running, not halted", () => {
    render(
      <Controls {...defaultProps} loaded={true} running={false} halted={false} />,
    );
    expect(screen.getByText("Step")).toBeEnabled();
  });

  it("shows tick count with formatted time", () => {
    render(<Controls {...defaultProps} tick={125_000} />);
    // 125,000 ticks at 125MHz = 1ms
    expect(screen.getByText(/125,000/)).toBeInTheDocument();
    expect(screen.getByText(/1\.00 ms/)).toBeInTheDocument();
  });

  it.each([[0.052, "0.052x"], [0.208, "0.21x"], [1.02, "1.0x"], [23.4, "23x"], [0.00002, "2e-5x"]])(
    "shows a speed of %d beside the selected one", (speed, text) => {
      const { container } = render(<Controls {...defaultProps} speed={speed} targetSpeed={1} />);
      const actual = container.querySelector<HTMLElement>(".speed-group .speed-actual")!;
      expect(actual).toHaveTextContent(`Actual speed ${text}`);
      expect(actual.dataset.slow).toBe(String(speed < 0.95));
    });

  it("does not call the speed slow without a target", () => {
    const { container } = render(<Controls {...defaultProps} speed={0.2} targetSpeed="unlimited" />);
    expect(container.querySelector<HTMLElement>(".speed-actual")!.dataset.slow).toBe("false");
  });

  it("shows no speed before it is measured", () => {
    const { container } = render(<Controls {...defaultProps} speed={undefined} />);
    expect(container.querySelector(".speed-actual")).toBeEmptyDOMElement();
  });

  it("calls onRun when Run clicked", () => {
    const onRun = vi.fn();
    render(<Controls {...defaultProps} onRun={onRun} />);
    fireEvent.click(screen.getByText("Run"));
    expect(onRun).toHaveBeenCalledOnce();
  });

  it("calls onPause when Pause clicked", () => {
    const onPause = vi.fn();
    render(<Controls {...defaultProps} running={true} onPause={onPause} />);
    fireEvent.click(screen.getByText("Pause"));
    expect(onPause).toHaveBeenCalledOnce();
  });

  it("calls onStep when Step clicked", () => {
    const onStep = vi.fn();
    render(<Controls {...defaultProps} onStep={onStep} />);
    fireEvent.click(screen.getByText("Step"));
    expect(onStep).toHaveBeenCalledOnce();
  });

  describe("speed selector", () => {
    it("renders speed selector with options", () => {
      render(<Controls {...defaultProps} />);
      const select = screen.getByRole("combobox", { name: /speed/i });
      expect(select).toBeInTheDocument();
    });

    it("labels unlimited speed Max", () => {
      render(<Controls {...defaultProps} targetSpeed="unlimited" />);
      const select = screen.getByRole("combobox", { name: /speed/i }) as HTMLSelectElement;
      expect(select.value).toBe("unlimited");
      expect(select.selectedOptions[0].text).toBe("Max");
    });

    it("shows '1x' when targetSpeed is 1", () => {
      render(<Controls {...defaultProps} targetSpeed={1} />);
      const select = screen.getByRole("combobox", { name: /speed/i }) as HTMLSelectElement;
      expect(select.value).toBe("1");
    });

    it("calls onSetTargetSpeed when changed to 1x", () => {
      const onSetTargetSpeed = vi.fn();
      render(<Controls {...defaultProps} onSetTargetSpeed={onSetTargetSpeed} />);
      const select = screen.getByRole("combobox", { name: /speed/i });
      fireEvent.change(select, { target: { value: "1" } });
      expect(onSetTargetSpeed).toHaveBeenCalledWith(1);
    });

    it("calls onSetTargetSpeed with 'unlimited' when selected", () => {
      const onSetTargetSpeed = vi.fn();
      render(<Controls {...defaultProps} targetSpeed={1} onSetTargetSpeed={onSetTargetSpeed} />);
      const select = screen.getByRole("combobox", { name: /speed/i });
      fireEvent.change(select, { target: { value: "unlimited" } });
      expect(onSetTargetSpeed).toHaveBeenCalledWith("unlimited");
    });
  });

});
