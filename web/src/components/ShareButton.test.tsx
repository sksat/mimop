import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ShareButton } from "./ShareButton";
import type { ShareStatus } from "../hooks/useShareLink";

function setup(status: ShareStatus) {
  const props = {
    share: vi.fn(), shareWithoutFirmware: vi.fn(), dismiss: vi.fn(), status,
  };
  const view = render(<ShareButton {...props} />);
  return { ...props, ...view };
}

describe("ShareButton", () => {
  it("keeps an empty live region mounted before sharing", () => {
    const { rerender } = setup({ kind: "idle" });
    const region = screen.getByRole("status");
    expect(region).toBeEmptyDOMElement();
    rerender(<ShareButton share={vi.fn()} shareWithoutFirmware={vi.fn()}
      dismiss={vi.fn()} status={{ kind: "copied", url: "https://example.com" }} />);
    expect(screen.getByRole("status")).toBe(region);
    expect(region).toHaveTextContent("Link copied to clipboard.");
  });

  it("offers a plain link when firmware is too large", () => {
    const props = setup({ kind: "too-large", sizeBytes: 2049 });
    expect(screen.getByRole("status")).toHaveTextContent("3 KB");
    const button = screen.getByRole("button", { name: "Copy link without firmware" });
    expect(button).toHaveClass("btn");
    fireEvent.click(button);
    expect(props.shareWithoutFirmware).toHaveBeenCalledOnce();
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
  });
});
