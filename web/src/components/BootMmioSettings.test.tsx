import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { BootMmioSettings } from "./BootMmioSettings";

const rom = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
const base = { board: "pico" as const, config: { mmio: "strict" as const, components: [], bootRom: null }, live: { mode: "direct" as const, mmio: "strict" as const }, running: false, busy: false, warnings: [], onMmio: vi.fn(), onRom: vi.fn(), onDirect: vi.fn() };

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
    const bytes = new Uint8Array(16384); bytes.set([1, 2, 3]);
    const file = new File([bytes], "boot.bin");
    fireEvent.change(screen.getByLabelText("Boot ROM file"), { target: { files: [file] } });
    await waitFor(() => expect(onRom).toHaveBeenCalledWith(bytes));
  });
  it("rejects a wrong sized ROM before reading it", async () => {
    const onRom = vi.fn();
    render(<BootMmioSettings {...base} onRom={onRom} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    fireEvent.change(screen.getByLabelText("Boot ROM file"), { target: { files: [new File([new Uint8Array(3)], "bad.bin")] } });
    expect(await screen.findByRole("alert")).toHaveTextContent("16384 bytes");
    expect(onRom).not.toHaveBeenCalled();
  });
  it("shows a read error when a correctly sized file cannot be read", async () => {
    const onRom = vi.fn();
    render(<BootMmioSettings {...base} onRom={onRom} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    const file = new File([new Uint8Array(16384)], "boot.bin");
    vi.spyOn(file, "arrayBuffer").mockRejectedValue(new Error("read failed"));
    fireEvent.change(screen.getByLabelText("Boot ROM file"), { target: { files: [file] } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not read");
    expect(onRom).not.toHaveBeenCalled();
  });
  it("shows the matching SoC licence note", () => {
    const { rerender } = render(<BootMmioSettings {...base} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByText(/Mark Owen also offers them under GPLv2/)).toBeVisible();
    rerender(<BootMmioSettings {...base} board="pico2" />);
    expect(screen.getByText(/pico-bootrom-rp2350 and its submodules.*BSD-3-Clause/)).toBeVisible();
  });
  it("shows unknown identity and pending versus active settings", () => {
    const { rerender } = render(<BootMmioSettings {...base} config={{ mmio: "lenient", components: [], bootRom: rom }} />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByText(/not one of the pinned official ROM images/)).toBeVisible();
    expect(screen.getByText(/Pending \(reload to apply\)/)).toBeVisible();
    rerender(<BootMmioSettings {...base} config={{ mmio: "lenient", components: [], bootRom: rom }} live={{ mode: "rom-flash", mmio: "lenient", ...rom }} warnings={["first access"]} />);
    expect(screen.getByText("Active")).toBeVisible();
    expect(screen.getByText("MMIO warnings (1)")).toBeVisible();
  });
  it("disables controls with a reason and omits ROM mode on non RP boards", () => {
    render(<BootMmioSettings {...base} board="arduino-uno" running disabledReason="Attach firmware first" />);
    fireEvent.click(screen.getByText("Boot & MMIO"));
    expect(screen.getByRole("combobox", { name: "MMIO policy" })).toBeDisabled();
    expect(screen.getByText("Attach firmware first")).toBeVisible();
    expect(screen.queryByRole("combobox", { name: "Boot mode" })).not.toBeInTheDocument();
    expect(screen.getByText(/without per-register warnings/)).toBeVisible();
  });
});
