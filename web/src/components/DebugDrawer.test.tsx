import { render, screen, fireEvent, cleanup } from "@testing-library/react";
import { describe, it, expect, vi, afterEach } from "vitest";
import { DebugDrawer } from "./DebugDrawer";
import { parseDebugSnapshot } from "./debugSnapshot";
import type { DebugSnapshotEnvelope } from "../worker/protocol";

afterEach(() => {
  cleanup();
});

function makeEnvelope(
  overrides: Partial<DebugSnapshotEnvelope> = {},
): DebugSnapshotEnvelope {
  return {
    schema_version: 1,
    board: "mock",
    tick: 0,
    profile: { total_steps: 0 },
    dma: {},
    pio: {},
    cpu: {
      arch_name: "MOCK-CPU",
      pc_byte_addr: 0,
      registers: [],
    },
    capabilities: {},
    ...overrides,
  };
}

describe("parseDebugSnapshot", () => {
  it("parses a well-formed envelope", () => {
    const json = JSON.stringify(makeEnvelope({ board: "pico2", tick: 7 }));
    const env = parseDebugSnapshot(json);
    expect(env).not.toBeNull();
    expect(env?.board).toBe("pico2");
    expect(env?.tick).toBe(7);
  });

  it("returns null on invalid JSON", () => {
    expect(parseDebugSnapshot("{not-json")).toBeNull();
  });

  it("returns null on schema_version mismatch", () => {
    const json = JSON.stringify({
      ...makeEnvelope(),
      schema_version: 2,
    });
    expect(parseDebugSnapshot(json)).toBeNull();
  });

  it("returns null when board or tick are missing", () => {
    expect(parseDebugSnapshot('{"schema_version":1}')).toBeNull();
  });
});

describe("DebugDrawer", () => {
  it("does not render when closed", () => {
    const subscribe = vi.fn();
    const unsubscribe = vi.fn();
    render(
      <DebugDrawer
        debugSnapshotRaw={null}
        subscribeDebugSnapshot={subscribe}
        unsubscribeDebugSnapshot={unsubscribe}
        open={false}
        onClose={() => {}}
      />,
    );
    expect(screen.queryByRole("complementary")).toBeNull();
    expect(subscribe).not.toHaveBeenCalled();
  });

  it("subscribes on open and unsubscribes on unmount", () => {
    const subscribe = vi.fn();
    const unsubscribe = vi.fn();
    const { unmount } = render(
      <DebugDrawer
        debugSnapshotRaw={null}
        subscribeDebugSnapshot={subscribe}
        unsubscribeDebugSnapshot={unsubscribe}
        open={true}
        onClose={() => {}}
      />,
    );
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(unsubscribe).not.toHaveBeenCalled();
    unmount();
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it("shows waiting placeholder before any snapshot arrives", () => {
    render(
      <DebugDrawer
        debugSnapshotRaw={null}
        subscribeDebugSnapshot={vi.fn()}
        unsubscribeDebugSnapshot={vi.fn()}
        open={true}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText(/Waiting for first snapshot/i)).toBeTruthy();
  });

  it("falls back gracefully on malformed envelope JSON", () => {
    render(
      <DebugDrawer
        debugSnapshotRaw={"{malformed"}
        subscribeDebugSnapshot={vi.fn()}
        unsubscribeDebugSnapshot={vi.fn()}
        open={true}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText(/could not be parsed/i)).toBeTruthy();
  });

  it("renders Pico 2 envelope: 16 DMA channels and full CPU register list", () => {
    // Build a pico2-shaped envelope with 16 DMA channels + a 55-entry
    // CPU register list matching the UI-1 pinned ARMv8-M schema.
    const channels = Array.from({ length: 16 }, (_, i) => ({
      read_addr: i,
      write_addr: 0,
      trans_count: 0,
      ctrl: 0,
      busy: false,
      en: false,
      remaining: 0,
    }));
    const registers = Array.from({ length: 55 }, (_, i) => ({
      name: `reg${i}`,
      value: i,
      bit_width: 32 as const,
    }));
    const envelope = makeEnvelope({
      board: "pico2",
      tick: 42,
      dma: { channels, intr: 0, ints: [0, 0, 0, 0] },
      cpu: {
        arch_name: "ARMv8-M",
        pc_byte_addr: 0x2000_0000,
        registers,
      },
    });

    render(
      <DebugDrawer
        debugSnapshotRaw={JSON.stringify(envelope)}
        subscribeDebugSnapshot={vi.fn()}
        unsubscribeDebugSnapshot={vi.fn()}
        open={true}
        onClose={() => {}}
      />,
    );

    // Meta row visible.
    expect(screen.getByText(/board: pico2/i)).toBeTruthy();
    expect(screen.getByText(/tick: 42/i)).toBeTruthy();

    // Switch to DMA tab and assert 16 channel rows are rendered (header
    // + 16 data rows).
    fireEvent.click(screen.getByRole("tab", { name: /dma/i }));
    const dmaTable = screen.getByRole("table");
    const dmaRows = dmaTable.querySelectorAll("tbody tr");
    expect(dmaRows.length).toBe(16);

    // Switch to CPU tab and assert 55 register rows.
    fireEvent.click(screen.getByRole("tab", { name: /cpu/i }));
    const cpuTable = screen.getByRole("table");
    const cpuRows = cpuTable.querySelectorAll("tbody tr");
    expect(cpuRows.length).toBe(55);
    expect(screen.getByText(/arch:/i).textContent).toContain("ARMv8-M");
  });

  it("shows 'N/A' style placeholder for boards without DMA/PIO", () => {
    const envelope = makeEnvelope({
      board: "arduino-uno",
      dma: {},
      pio: {},
      cpu: {
        arch_name: "AVR ATmega328P",
        pc_byte_addr: 0,
        registers: [{ name: "r0", value: 0, bit_width: 8 }],
      },
    });
    render(
      <DebugDrawer
        debugSnapshotRaw={JSON.stringify(envelope)}
        subscribeDebugSnapshot={vi.fn()}
        unsubscribeDebugSnapshot={vi.fn()}
        open={true}
        onClose={() => {}}
      />,
    );
    fireEvent.click(screen.getByRole("tab", { name: /dma/i }));
    expect(screen.getByText(/No DMA channels advertised/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: /pio/i }));
    expect(screen.getByText(/No PIO blocks advertised/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("tab", { name: /cpu/i }));
    // AVR CPU still renders arch + at least one register.
    expect(screen.getByText(/arch:/i).textContent).toContain("AVR");
  });
});
