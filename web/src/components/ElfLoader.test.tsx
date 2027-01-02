import type { Sample } from "../samples";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ElfLoader } from "./ElfLoader";

const base = {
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
  it("keeps focus on the sample row while its load completes", () => {
    const sample: Sample = {
      id: "blink",
      boards: ["pico"],
      title: "Blink",
      description: "Toggles LED",
      file: "blink.elf",
      size: 1,
      sha256: "a".repeat(64),
      license: "MPL-2.0",
      source: ["blink.s"],
    };
    const onLoadSample = vi.fn();
    const { rerender } = render(
      <ElfLoader {...base} samples={[sample]} onLoadSample={onLoadSample} />,
    );
    const button = screen.getByRole("button", { name: "Blink: Toggles LED" });
    button.focus();
    fireEvent.click(button);
    rerender(
      <ElfLoader
        {...base}
        state="loading"
        disabled
        loadInProgress
        samples={[sample]}
        onLoadSample={onLoadSample}
      />,
    );
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveFocus();
    fireEvent.click(button);
    expect(onLoadSample).toHaveBeenCalledOnce();
    rerender(
      <ElfLoader
        {...base}
        state="ready"
        samples={[sample]}
        onLoadSample={onLoadSample}
      />,
    );
    expect(button).toHaveFocus();
  });

  it("loads a sample in one click from a single list", () => {
    const samples: Sample[] = ["first", "second"].map((id) => ({
      id,
      boards: ["pico"],
      title: id,
      description: id,
      file: `${id}.elf`,
      size: 1,
      sha256: "a".repeat(64),
      license: "MPL-2.0",
      source: ["source"],
    }));
    const onLoadSample = vi.fn();
    render(<ElfLoader {...base} samples={samples} onLoadSample={onLoadSample} />);
    expect(screen.queryByRole("combobox")).toBeNull();
    expect(screen.getAllByRole("button", { name: /second/ })).toHaveLength(1);
    expect(onLoadSample).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "second: second" }));
    expect(onLoadSample).toHaveBeenCalledWith(samples[1]);
  });
  it("marks the current sample after firmware loads", () => {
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
        currentSample="blink"
        samples={[sample]}
        onLoadSample={vi.fn()}
      />,
    );
    expect(screen.getByRole("heading", { name: "Samples" })).toBeVisible();
    expect(screen.getByRole("button", { name: /Blink:/ })).toHaveAttribute("aria-current", "true");
  });
  it("opens a labelled file input from its button", () => {
    render(<ElfLoader {...base} />);
    const input = screen.getByLabelText("Firmware file") as HTMLInputElement;
    const click = vi.spyOn(input, "click");
    const button = screen.getByRole("button", { name: "Open file…" });
    fireEvent.click(button);
    expect(click).toHaveBeenCalledOnce();
  });

  it("keeps Open file focused when loading blocks it", () => {
    const { rerender } = render(<ElfLoader {...base} />);
    const button = screen.getByRole("button", { name: "Open file…" });
    const input = screen.getByLabelText("Firmware file") as HTMLInputElement;
    const click = vi.spyOn(input, "click");
    button.focus();
    rerender(<ElfLoader {...base} state="loading" disabled />);
    expect(button).toHaveAttribute("title", "Wait for firmware to finish loading");
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveFocus();
    fireEvent.click(button);
    expect(click).not.toHaveBeenCalled();
  });

  it("keeps Try again focused while a retry is loading", () => {
    const onRetry = vi.fn();
    const failed = {
      ...base,
      state: "load-failed" as const,
      loadError: "Invalid ELF",
      loadErrorKind: "load" as const,
      onRetry,
    };
    const { rerender } = render(<ElfLoader {...failed} />);
    const button = screen.getByRole("button", { name: "Try again" });
    button.focus();
    rerender(<ElfLoader {...failed} disabled />);
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveFocus();
    fireEvent.click(button);
    expect(onRetry).not.toHaveBeenCalled();
  });

  it("reads a selected file with its name", async () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} onLoad={onLoad} />);
    fireEvent.change(screen.getByLabelText("Firmware file"), { target: { files: [new File([new Uint8Array([1, 2])], "test.elf")] } });
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([1, 2]), "test.elf"));
  });

  it("rejects oversized snapshots before reading the payload", async () => {
    const onReadError = vi.fn();
    const onSnapshot = vi.fn();
    render(<ElfLoader {...base} onReadError={onReadError} onSnapshot={onSnapshot} />);
    const file = new File(["MIMOPSAV"], "large.bin");
    Object.defineProperty(file, "size", { value: 8 * 1024 * 1024 + 1 });
    const read = vi.spyOn(file, "arrayBuffer");
    fireEvent.change(screen.getByLabelText("Firmware file"), { target: { files: [file] } });
    await vi.waitFor(() => expect(onReadError).toHaveBeenCalledWith("large.bin", expect.stringContaining("8 MiB")));
    expect(read).not.toHaveBeenCalled();
    expect(onSnapshot).not.toHaveBeenCalled();
  });

  it("accepts a page-wide file drop", async () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} onLoad={onLoad} />);
    const file = new File([new Uint8Array([3])], "drop.elf");
    fireEvent.dragEnter(document.body, { dataTransfer: { types: ["Files"] } });
    expect(screen.getByText("Drop file to load")).toBeInTheDocument();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [file] } });
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([3]), "drop.elf"));
  });

  it("copies a dropped UF2 file to the drive of BOOTSEL mode", async () => {
    const onLoad = vi.fn(), onCopy = vi.fn(async () => true);
    render(<ElfLoader {...base} drive="RPI-RP2" onCopy={onCopy} onLoad={onLoad} />);
    fireEvent.dragEnter(document.body, { dataTransfer: { types: ["Files"] } });
    expect(screen.getByText("Drop a .uf2 file on RPI-RP2")).toBeInTheDocument();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File([new Uint8Array([85])], "new.UF2")] } });
    await vi.waitFor(() => expect(onCopy).toHaveBeenCalledWith(new Uint8Array([85]), "new.UF2"));
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File([new Uint8Array([3])], "new.elf")] } });
    await vi.waitFor(() => expect(onLoad).toHaveBeenCalledWith(new Uint8Array([3]), "new.elf"));
    expect(onCopy).toHaveBeenCalledOnce();
  });

  it("rejects a drop while disabled and explains why", () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} disabled disabledReason="Stop the scenario first" onLoad={onLoad} />);
    expect(screen.getByRole("button", { name: "Open file…" }))
      .toHaveAttribute("aria-disabled", "true");
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File(["x"], "x.elf")] } });
    expect(onLoad).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent("Stop the scenario first");
  });
  it("shows the blocked reason in the drop overlay and clears the message on state change", () => {
    const { rerender } = render(<ElfLoader {...base} disabled disabledReason="Stop the scenario first" />);
    fireEvent.dragEnter(document.body, { dataTransfer: { types: ["Files"] } });
    expect(screen.getByText("Stop the scenario first")).toBeVisible();
    fireEvent.drop(document.body, { dataTransfer: { types: ["Files"], files: [new File(["x"], "x.elf")] } });
    expect(screen.getByRole("status")).toHaveTextContent("Stop the scenario first");
    rerender(<ElfLoader {...base} state="loading" disabled />);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("rejects a drop while a load is in flight", () => {
    const onLoad = vi.fn();
    render(<ElfLoader {...base} state="loading" fileName="busy.elf" onLoad={onLoad} />);
    expect(screen.getByText("Loading busy.elf…")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open file…" }))
      .toHaveAttribute("aria-disabled", "true");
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
    expect(screen.getByRole("button", { name: "Open file…" })).toBeEnabled();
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

it("routes a renamed ZIP and a manifest to the project picker without loading firmware",async()=>{
  const onProject = vi.fn();
  const onLoad = vi.fn();
  render(<ElfLoader {...base} onProject={onProject} onLoad={onLoad}/>);
  for (const file of [new File(["PK\x03\x04"],"game.bin"), new File(["name"],"mimop.toml")]) {
    fireEvent.drop(document.body,{dataTransfer:{types:["Files"],files:[file]}});
    await vi.waitFor(()=>expect(onProject).toHaveBeenCalledWith(file));
  }
  expect(onLoad).not.toHaveBeenCalled();
});
