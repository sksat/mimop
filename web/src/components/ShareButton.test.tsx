import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShareButton } from "./ShareButton";
import type { ShareStatus } from "../hooks/useShareLink";

function setup(status: ShareStatus) {
  const props = {
    share: vi.fn(), shareWithoutFirmware: vi.fn(), shareWithoutScenario: vi.fn(),
    hasScenario: false, includeScenario: true, setIncludeScenario: vi.fn(), dismiss: vi.fn(), status,
  };
  const view = render(<ShareButton {...props} />);
  return { ...props, ...view };
}

describe("ShareButton", () => {
  it("enables the current-state choice only for a paused loaded emulator", () => {
    const props = setup({ kind: "idle" });
    const checkbox = screen.getByRole("checkbox", { name: "Include snapshot" });
    expect(checkbox).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(checkbox);
    expect(checkbox).not.toBeChecked();
    const setIncludeState = vi.fn();
    props.rerender(<ShareButton {...props} stateEnabled includeState setIncludeState={setIncludeState} />);
    expect(checkbox).toBeChecked();
    fireEvent.click(checkbox);
    expect(setIncludeState).toHaveBeenCalledWith(false);
  });
  it("offers a checked scenario option and a scenario-free size fallback", () => {
    const props = setup({ kind: "too-large", sizeBytes: 65537, limit: "raw", field: "scenario" });
    props.rerender(<ShareButton {...props} hasScenario includeScenario />);
    expect(screen.getByRole("checkbox", { name: "Include scenario" })).toBeChecked();
    fireEvent.click(screen.getByRole("checkbox", { name: "Include scenario" }));
    expect(props.setIncludeScenario).toHaveBeenCalledWith(false);
    expect(screen.getByRole("status")).toHaveTextContent("limit is 64 KiB");
    fireEvent.click(screen.getByRole("button", { name: "Copy link without scenario" }));
    expect(props.shareWithoutScenario).toHaveBeenCalledOnce();
  });
  it("offers a state-free link when the state exceeds its limit", () => {
    const props = setup({ kind: "too-large", sizeBytes: 41_000, limit: "encoded", field: "state" });
    const shareWithoutState = vi.fn();
    props.rerender(<ShareButton {...props} shareWithoutState={shareWithoutState} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy link without snapshot" }));
    expect(shareWithoutState).toHaveBeenCalledOnce();
  });
  it.each([
    { field: "state" as const, drop: undefined },
    { field: "fragment" as const, drop: "state" as const },
  ])("offers a state file when $field cannot be shared", ({ field, drop }) => {
    const props = setup({ kind: "too-large", sizeBytes: 50_000, limit: "encoded", field, drop, include: { firmware: false, scenario: false, state: true } });
    const downloadState = vi.fn();
    props.rerender(<ShareButton {...props} stateEnabled downloadState={downloadState} shareWithoutDropped={drop ? vi.fn() : undefined} />);
    const save = screen.getByRole("button", { name: "Save snapshot…" });
    expect(save).toHaveAttribute("title", "The firmware, memory, registers and time at this moment, as a file");
    fireEvent.click(save);
    expect(downloadState).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "Copy link without snapshot" })).toBeInTheDocument();
  });
  it("follows the hook's choice of what to drop from an overflowing fragment", () => {
    const include = { firmware: true, scenario: true, state: true };
    const props = setup({ kind: "too-large", sizeBytes: 50_000, limit: "encoded", field: "fragment", drop: "state", include });
    const shareWithoutDropped = vi.fn();
    props.rerender(<ShareButton {...props} shareWithoutDropped={shareWithoutDropped} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy link without snapshot" }));
    expect(shareWithoutDropped).toHaveBeenCalledOnce();
    expect(props.shareWithoutFirmware).not.toHaveBeenCalled();
    props.rerender(<ShareButton {...props} shareWithoutDropped={shareWithoutDropped}
      status={{ kind: "too-large", sizeBytes: 50_000, limit: "encoded", field: "fragment", drop: null, include }} />);
    expect(screen.queryByRole("button", { name: /Copy link without/ })).toBeNull();
  });
  it("keeps an empty live region mounted before sharing", () => {
    const { rerender } = setup({ kind: "idle" });
    const region = screen.getByRole("status");
    expect(region).toBeEmptyDOMElement();
    rerender(<ShareButton share={vi.fn()} shareWithoutFirmware={vi.fn()}
      shareWithoutScenario={vi.fn()} hasScenario={false} includeScenario={true} setIncludeScenario={vi.fn()}
      dismiss={vi.fn()} status={{ kind: "copied", url: "https://example.com", description: "Pico, no firmware, speed unlimited" }} />);
    expect(screen.getByRole("status")).toBe(region);
    expect(region).toHaveTextContent("Link copied: Pico, no firmware, speed unlimited.");
  });

  it("offers a plain link when firmware is too large", () => {
    const props = setup({ kind: "too-large", sizeBytes: 2049, limit: "encoded", field: "firmware" });
    expect(screen.getByRole("status")).toHaveTextContent("3 KiB, the limit is 32 KiB");
    const button = screen.getByRole("button", { name: "Copy link without firmware" });
    expect(button).toHaveClass("btn");
    fireEvent.click(button);
    expect(props.shareWithoutFirmware).toHaveBeenCalledOnce();
    props.rerender(<ShareButton {...props} status={{ kind: "copied", url: "#", description: "Pico, no firmware, speed unlimited" }} />);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Copy link" }));
  });

  it("focuses the read-only URL after copy failure", () => {
    setup({ kind: "copy-failed", url: "https://example.com/#v=1" });
    expect(screen.getByRole("status")).toHaveTextContent("Copy failed");
    const input = screen.getByRole("textbox", { name: "Share link" });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("readonly");
    expect(input).toHaveValue("https://example.com/#v=1");
  });

  it("shows errors and dismisses notices", () => {
    const props = setup({ kind: "error", message: "Cannot compress" });
    expect(screen.getByRole("status")).toHaveTextContent("Cannot compress");
    const button = screen.getByRole("button", { name: "Dismiss share notice" });
    expect(button).toHaveClass("btn");
    fireEvent.click(button);
    expect(props.dismiss).toHaveBeenCalledOnce();
    props.rerender(<ShareButton {...props} status={{ kind: "idle" }} />);
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Copy link" }));
  });
});
