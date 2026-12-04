import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { Controls } from "./Controls";
import type { SpeedTarget } from "../worker/protocol";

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
  debugDrawerOpen: false,
  onToggleDebugDrawer: vi.fn(),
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

  it("shows speed when provided", () => {
    const { container } = render(<Controls {...defaultProps} tick={1000} speed={0.05} />);
    expect(container.querySelector(".tick-speed")).toHaveTextContent("5.0% realtime");
  });

  it("hides speed when undefined", () => {
    render(<Controls {...defaultProps} speed={undefined} />);
    expect(screen.queryByText(/realtime/)).not.toBeInTheDocument();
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

    it("shows 'Unlimited' as default selected", () => {
      render(<Controls {...defaultProps} targetSpeed="unlimited" />);
      const select = screen.getByRole("combobox", { name: /speed/i }) as HTMLSelectElement;
      expect(select.value).toBe("unlimited");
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

    it("shows target speed label when not unlimited", () => {
      render(<Controls {...defaultProps} targetSpeed={1} speed={0.8} tick={1000} />);
      expect(screen.getByText(/realtime/)).toBeInTheDocument();
    });
  });

  describe("debug drawer toggle", () => {
    it("shows 'Debug' when drawer is closed", () => {
      render(<Controls {...defaultProps} debugDrawerOpen={false} />);
      expect(screen.getByText("Debug")).toBeInTheDocument();
    });

    it("shows 'Debug' when drawer is open", () => {
      render(<Controls {...defaultProps} debugDrawerOpen={true} />);
      expect(screen.getByText("Debug")).toBeInTheDocument();
    });

    it("calls onToggleDebugDrawer when clicked", () => {
      const onToggleDebugDrawer = vi.fn();
      render(
        <Controls
          {...defaultProps}
          debugDrawerOpen={false}
          onToggleDebugDrawer={onToggleDebugDrawer}
        />,
      );
      fireEvent.click(screen.getByText("Debug"));
      expect(onToggleDebugDrawer).toHaveBeenCalledOnce();
    });

    it("aria-expanded reflects drawer state", () => {
      const { rerender } = render(
        <Controls {...defaultProps} debugDrawerOpen={false} />,
      );
      expect(
        screen.getByRole("button", { name: "Debug" }),
      ).toHaveAttribute("aria-expanded", "false");
      rerender(<Controls {...defaultProps} debugDrawerOpen={true} />);
      expect(
        screen.getByRole("button", { name: "Debug" }),
      ).toHaveAttribute("aria-expanded", "true");
    });
  });
});
