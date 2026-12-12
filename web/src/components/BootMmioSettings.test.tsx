import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BootMmioSettings } from "./BootMmioSettings";

const rom = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const base = { board: "pico" as const, config: { mmio: "strict" as const, bootRom: null }, live: { mode: "direct" as const, mmio: "strict" as const }, running: false, busy: false, warnings: [], onMmio: vi.fn(), onRom: vi.fn(), onDirect: vi.fn() };

describe("BootMmioSettings", () => {
  it("starts collapsed, hides the ROM input, and names the RP2350 script", () => {
    render(<BootMmioSettings {...base} board="pico2" />);
    expect(screen.getByRole("group", { name: "Boot & MMIO settings" })).not.toHaveAttribute("open");
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByLabelText("Boot ROM file")).not.toBeVisible();
    expect(screen.getByText(/scripts\/fetch-rp2350-bootrom\.sh/)).toBeVisible();
  });
  it("renders accessible selectors and sends ROM file bytes", async () => {
    const onRom = vi.fn();
    render(<BootMmioSettings {...base} onRom={onRom} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    fireEvent.change(screen.getByRole("combobox", { name: "MMIO policy" }), { target: { value: "lenient" } });
    expect(base.onMmio).toHaveBeenCalledWith("lenient");
    const file = new File([new Uint8Array([1, 2, 3])], "boot.bin");
    fireEvent.change(screen.getByLabelText("Boot ROM file"), { target: { files: [file] } });
    await waitFor(() => expect(onRom).toHaveBeenCalledWith(new Uint8Array([1, 2, 3])));
  });
  it("shows unknown identity and pending versus active settings", () => {
    const { rerender } = render(<BootMmioSettings {...base} config={{ mmio: "lenient", bootRom: rom }} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByText(/not one of the pinned official ROM images/)).toBeVisible();
    expect(screen.getByText(/Pending \(reload to apply\)/)).toBeVisible();
    rerender(<BootMmioSettings {...base} config={{ mmio: "lenient", bootRom: rom }} live={{ mode: "rom-flash", mmio: "lenient", ...rom }} warnings={["first access"]} />);
    expect(screen.getByText("Active")).toBeVisible();
    expect(screen.getByText("MMIO warnings (1)")).toBeVisible();
  });
  it("disables controls with a reason and omits ROM mode on non RP boards", () => {
    render(<BootMmioSettings {...base} board="arduino-uno" running disabledReason="Attach firmware first" />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByRole("combobox", { name: "MMIO policy" })).toBeDisabled();
    expect(screen.getByText("Attach firmware first")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Boot mode" })).not.toBeInTheDocument();
  });
});
