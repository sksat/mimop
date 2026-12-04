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
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Share" }));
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
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Share" }));
  });
});
