import type { Sample } from "../samples";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ElfLoader } from "./ElfLoader";

const base = {
  boardName: "Raspberry Pi Pico",
  state: "no-firmware" as const,
  fileName: null,
  loadError: null,
  loadErrorKind: null,
  disabled: false,
  onLoad: vi.fn(),
  onReadError: vi.fn(),
  onRetry: vi.fn(),
};

describe("ElfLoader", () => {
  it("shows board samples and loads selected bytes", async () => {
    const onLoad = vi.fn();
    const sample: Sample = { id: "blink", boards: ["pico"], title: "Blink", description: "Toggles LED", file: "blink.elf", size: 2, sha256: "abc", license: "MPL-2.0", source: ["blink.s"] };
    const onLoadSample = vi.fn(async () => onLoad(new Uint8Array([1, 2]), "blink.elf"));
    const { rerender } = render(<ElfLoader {...base} samples={[sample]} onLoadSample={onLoadSample} onLoad={onLoad} />);
    expect(screen.getByRole("group", { name: "Try a sample" })).toBeVisible();
    const row = screen.getByRole("button", { name: "Blink: Toggles LED" });
    expect(row).toHaveClass("elf-sample-row");
    fireEvent.click(row);
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([1, 2]), "blink.elf"));
    rerender(<ElfLoader {...base} samples={[]} onLoadSample={onLoadSample} />);
    expect(screen.queryByText("Try a sample")).not.toBeInTheDocument();
  });

  it("labels the sample selector once after firmware loads", () => {
    const sample: Sample = {
      id: "blink",
      boards: ["pico"],
      title: "Blink",
      description: "Toggles LED",
      file: "blink.elf",
      size: 2,
      sha256: "abc",
      license: "MPL-2.0",
      source: ["blink.s"],
    };
    render(
      <ElfLoader
        {...base}
        state="ready"
        fileName="blink.elf"
        samples={[sample]}
        onLoadSample={vi.fn()}
      />,
    );
    expect(screen.getByRole("combobox", { name: "Try a sample" })).toBeVisible();
  });
  it("opens a labelled file input from its button", () => {
    render(<ElfLoader {...base} />);
    const input = screen.getByLabelText("Firmware file") as HTMLInputElement;
    const click = vi.spyOn(input, "click");
    const button = screen.getByRole("button", { name: "Choose ELF file" });
    fireEvent.click(button);
    expect(click).toHaveBeenCalledOnce();
    expect(screen.getByText("Load firmware to start")).toBeInTheDocument();
  });

  it("reads a selected file with its name", async () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} onLoad={onLoad} />);
    fireEvent.change(screen.getByLabelText("Firmware file"), { target: { files: [new File([new Uint8Array([1, 2])], "test.elf")] } });
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([1, 2]), "test.elf"));
  });

  it("accepts a page-wide file drop", async () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} onLoad={onLoad} />);
    const file = new File([new Uint8Array([3])], "drop.elf");
    fireEvent.dragEnter(document.body, { dataTransfer: { types: ["Files"] } });
    expect(screen.getByText("Drop ELF file to load")).toBeInTheDocument();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [file] } });
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([3]), "drop.elf"));
  });

  it("rejects a drop while disabled and explains why", () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} disabled onLoad={onLoad} />);
    expect(screen.getByRole("button", { name: "Choose ELF file" })).toBeDisabled();
    expect(screen.getByText("Pause the emulator to load other firmware")).toBeVisible();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File(["x"], "x.elf")] } });
    expect(onLoad).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent("Pause the emulator to load other firmware");
  });

  it("rejects a drop while a load is in flight", () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} state="loading" fileName="busy.elf" onLoad={onLoad} />);
    expect(screen.getByText("Loading busy.elf…")).toBeVisible();
    expect(screen.getByRole("button", { name: "Choose ELF file" })).toBeDisabled();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File(["x"], "x.elf")] } });
    expect(onLoad).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent("Wait for firmware to finish loading");
  });

  it("rejects a page drop during a sample fetch", () => {
    const onLoad = vi.fn();
    render(
      <ElfLoader
        {...base}
        disabled
        loadInProgress
        onLoad={onLoad}
      />,
    );
    fireEvent.drop(document.body, {
      dataTransfer: {
        types: ["Files"],
        files: [new File(["x"], "drop.elf")],
      },
    });
    expect(onLoad).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent(
      "Wait for firmware to finish loading",
    );
  });

  it("identifies a failed file read and retries the same file", async () => {
    const onLoad = vi.fn();
    const onReadError = vi.fn();
    const file = new File(["valid"], "retry.elf");
    const read = vi.spyOn(file, "arrayBuffer").mockRejectedValueOnce(new Error("disk error"));
    render(
      <ElfLoader
        {...base}
        state="load-failed"
        fileName="retry.elf"
        loadError="Disk unavailable."
        loadErrorKind="read"
        onLoad={onLoad}
        onReadError={onReadError}
      />,
    );
    fireEvent.change(screen.getByLabelText("Firmware file"), { target: { files: [file] } });
    await vi.waitFor(() => expect(onReadError).toHaveBeenCalledWith("retry.elf", expect.stringContaining("disk error")));
    read.mockResolvedValueOnce(new Uint8Array([4]).buffer);
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([4]), "retry.elf"));
  });

  it("shows loaded name and retries a failed load", () => {
    const onRetry = vi.fn();
    const { rerender } = render(<ElfLoader {...base} state="ready" fileName="blink.elf" onRetry={onRetry} />);
    expect(screen.getByText("blink.elf")).toBeVisible();
    expect(screen.getByRole("button", { name: "Choose ELF file" })).toBeEnabled();
    rerender(
      <ElfLoader
        {...base}
        state="load-failed"
        fileName="bad.elf"
        loadError="Could not load bad.elf: invalid ELF."
        loadErrorKind="load"
        onRetry={onRetry}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("bad.elf");
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledOnce();
  });
});
