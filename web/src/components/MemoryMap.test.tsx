import { render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { MemoryMap } from "./MemoryMap";

const snapshot = (pc: number, sp: number) => JSON.stringify({
  schema_version: 1, board: "x", tick: 0, profile: {}, dma: {}, pio: {},
  cpu: { arch_name: "x", pc_byte_addr: pc, registers: [{ name: "sp", value: sp, bit_width: 32 }] },
});
const map = (props: Partial<Parameters<typeof MemoryMap>[0]>) => render(<MemoryMap board="nucleo-h743zi2" parts={null}
  debugSnapshotRaw={null} subscribe={vi.fn()} unsubscribe={vi.fn()} {...props} />);

it("shows used memories and names the others", () => {
  map({ parts: [{ kind: "code", start: 0x0800_0000, size: 1024 }], debugSnapshotRaw: snapshot(0x0800_0010, 0x2000_1000) });
  expect(screen.getAllByRole("figure").map(f => f.querySelector("figcaption")!.textContent)).toEqual([
    "Flash 1 KB of 2 MB used", "DTCM 0 B of 128 KB used",
  ]);
  expect(screen.getByTitle("pc 0x08000010")).toBeVisible();
  expect(screen.getByTitle("sp 0x20001000")).toBeVisible();
  expect(screen.getByText(/^Not used: ITCM 64 KB, AXI SRAM 512 KB/)).toBeVisible();
});

it("puts the highest address on top", () => {
  map({ board: "pico", parts: [{ kind: "data", start: 0x2000_0000, size: 1024 }] });
  const sram = screen.getAllByRole("figure")[1];
  expect(within(sram).getAllByRole("listitem").map(li => li.dataset.kind)).toEqual(["free", "data"]);
});

it("gives AVR data addresses as the CPU sees them", () => {
  map({ board: "arduino-uno", parts: [], debugSnapshotRaw: snapshot(0, 0x08ff) });
  expect(screen.getByTitle("sp 0x000008FF")).toBeVisible();
});

it("asks for an ELF file when it knows nothing about the firmware", () => {
  map({});
  expect(screen.getByText(/Load an ELF file/)).toBeVisible();
});

it("asks for snapshots only while it is shown", () => {
  const subscribe = vi.fn(), unsubscribe = vi.fn();
  const { unmount } = map({ subscribe, unsubscribe });
  expect(subscribe).toHaveBeenCalledOnce();
  expect(unsubscribe).not.toHaveBeenCalled();
  unmount();
  expect(unsubscribe).toHaveBeenCalledOnce();
});
