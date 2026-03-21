import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { ElfLoader } from "./ElfLoader";

describe("ElfLoader", () => {
  it("renders drop zone text", () => {
    render(<ElfLoader onLoad={vi.fn()} disabled={false} />);
    expect(
      screen.getByText("Drop ELF file here or click to select"),
    ).toBeInTheDocument();
  });

  it("calls onLoad with Uint8Array when file is selected", async () => {
    const onLoad = vi.fn();
    render(<ElfLoader onLoad={onLoad} disabled={false} />);

    const content = new Uint8Array([0x7f, 0x45, 0x4c, 0x46]);
    const file = new File([content], "test.elf", {
      type: "application/octet-stream",
    });

    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    fireEvent.change(input, { target: { files: [file] } });

    // Wait for arrayBuffer promise to resolve
    await vi.waitFor(() => {
      expect(onLoad).toHaveBeenCalledOnce();
    });

    const arg = onLoad.mock.calls[0][0];
    expect(arg).toBeInstanceOf(Uint8Array);
    expect(Array.from(arg)).toEqual([0x7f, 0x45, 0x4c, 0x46]);
  });

  it("shows disabled state with reduced opacity", () => {
    const { container } = render(
      <ElfLoader onLoad={vi.fn()} disabled={true} />,
    );
    const dropZone = container.firstChild as HTMLElement;
    expect(dropZone.style.opacity).toBe("0.5");
    expect(dropZone.style.cursor).toBe("not-allowed");
  });

  it("shows enabled state with full opacity", () => {
    const { container } = render(
      <ElfLoader onLoad={vi.fn()} disabled={false} />,
    );
    const dropZone = container.firstChild as HTMLElement;
    expect(dropZone.style.opacity).toBe("1");
    expect(dropZone.style.cursor).toBe("pointer");
  });

  it("shows dragging state visual feedback", () => {
    const { container } = render(
      <ElfLoader onLoad={vi.fn()} disabled={false} />,
    );
    const dropZone = container.firstChild as HTMLElement;

    // Before drag: default border color (jsdom converts to rgb)
    expect(dropZone.style.borderColor).toBe("rgb(85, 85, 85)");

    // During dragOver
    fireEvent.dragOver(dropZone, { preventDefault: vi.fn() });
    expect(dropZone.style.borderColor).toBe("rgb(74, 158, 255)");

    // After dragLeave
    fireEvent.dragLeave(dropZone);
    expect(dropZone.style.borderColor).toBe("rgb(85, 85, 85)");
  });

  it("does not trigger file input click when disabled", () => {
    const { container } = render(
      <ElfLoader onLoad={vi.fn()} disabled={true} />,
    );
    const input = document.querySelector('input[type="file"]') as HTMLInputElement;
    const clickSpy = vi.spyOn(input, "click");

    fireEvent.click(container.firstChild as HTMLElement);
    expect(clickSpy).not.toHaveBeenCalled();
  });
});
