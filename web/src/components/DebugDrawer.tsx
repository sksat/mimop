import { useEffect, useMemo, useRef, useState } from "react";
import type { DebugSnapshotEnvelope } from "../worker/protocol";
import { parseDebugSnapshot } from "./debugSnapshot";

export type DebugTab = "profile" | "dma" | "pio" | "cpu";

interface DebugDrawerProps {
  /** Raw envelope JSON string from the worker (null before first arrival). */
  debugSnapshotRaw: string | null;
  /**
   * Subscribes the worker to periodic snapshot pushes on mount, and
   * unsubscribes on unmount. The `intervalMs` is passed straight
   * through — omit to use the worker's default (250ms).
   */
  subscribeDebugSnapshot: (intervalMs?: number) => void;
  unsubscribeDebugSnapshot: () => void;
  /** True when the drawer overlay is visible. */
  open: boolean;
  /** Called when the user clicks the close button. */
  onClose: () => void;
}

/**
 * UI-5: integrated debug snapshot drawer.
 *
 * Renders the four canonical sections of the `DebugSnapshotEnvelope`
 * (profile / DMA / PIO / CPU) behind a tab strip. Subscribes on mount
 * and unsubscribes on unmount so a closed drawer costs the worker zero
 * `snapshot_all_json` calls per frame.
 *
 * Envelope parsing is defensive: a malformed JSON string, a mismatched
 * `schema_version`, or a missing nested section degrades to a "no
 * data" placeholder rather than crashing the drawer.
 */
export function DebugDrawer({
  debugSnapshotRaw,
  subscribeDebugSnapshot,
  unsubscribeDebugSnapshot,
  open,
  onClose,
}: DebugDrawerProps) {
  const [activeTab, setActiveTab] = useState<DebugTab>("profile");
  const drawerRef = useRef<HTMLElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const returnFocusRef = useRef<HTMLElement | null>(null);
  const onCloseRef = useRef(onClose);
  const [modal, setModal] = useState(false);
  // Read by the keydown listener, which is installed once per open.
  const modalRef = useRef(false);
  useEffect(() => {
    modalRef.current = modal;
  }, [modal]);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    if (!window.matchMedia) return;
    const query = window.matchMedia("(max-width: 899px)");
    const update = () => setModal(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);

  useEffect(() => {
    if (!open) return;
    returnFocusRef.current =
      document.activeElement instanceof HTMLElement
        ? document.activeElement
        : null;
    closeRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onCloseRef.current();
        returnFocusRef.current?.focus();
      }
      // Trap Tab only while the drawer covers the page (modal); on wide
      // screens it sits beside the workbench and Tab must leave it.
      if (event.key !== "Tab" || !modalRef.current) return;
      const items = drawerRef.current?.querySelectorAll<HTMLElement>(
        'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])',
      );
      if (!items?.length) return;
      const first = items[0];
      const last = items[items.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("keydown", onKeyDown);
      returnFocusRef.current?.focus();
    };
  }, [open]);

  // Mount/unmount lifecycle. Guard the effect on `open` so a hidden
  // drawer never subscribes — that would defeat the whole point of the
  // interval-guard on the worker side.
  useEffect(() => {
    if (!open) return;
    subscribeDebugSnapshot();
    return () => {
      unsubscribeDebugSnapshot();
    };
  }, [open, subscribeDebugSnapshot, unsubscribeDebugSnapshot]);

  // UI-5 follow-up: gate parsing on `open` too. When the drawer is
  // closed we never render the parsed sections, so paying the JSON.parse
  // cost is pure waste (and a stale envelope should re-parse on next
  // open anyway).
  const envelope = useMemo<DebugSnapshotEnvelope | null>(() => {
    if (!open || !debugSnapshotRaw) return null;
    return parseDebugSnapshot(debugSnapshotRaw);
  }, [open, debugSnapshotRaw]);

  if (!open) return null;

  return (
    <aside
      ref={drawerRef}
      className="debug-drawer"
      role={modal ? "dialog" : "complementary"}
      aria-modal={modal ? "true" : undefined}
      aria-labelledby="debug-drawer-title"
    >
      <div className="debug-drawer-header">
        <h2 className="debug-drawer-title" id="debug-drawer-title">
          Debug snapshot
        </h2>
        {envelope && (
          <div className="debug-drawer-meta">
            <span>board: {envelope.board}</span>
            <span>tick: {envelope.tick}</span>
          </div>
        )}
        <button
          ref={closeRef}
          type="button"
          className="debug-drawer-close"
          onClick={onClose}
          aria-label="Close debug drawer"
        >
          &times;
        </button>
      </div>
      <nav className="debug-drawer-tabs" role="tablist">
        {(["profile", "dma", "pio", "cpu"] as const).map((tab) => (
          <button
            key={tab}
            type="button"
            role="tab"
            id={`debug-drawer-tab-${tab}`}
            aria-selected={activeTab === tab}
            aria-controls={`debug-drawer-tabpanel-${tab}`}
            className={
              activeTab === tab
                ? "debug-drawer-tab debug-drawer-tab-active"
                : "debug-drawer-tab"
            }
            onClick={() => setActiveTab(tab)}
          >
            {tab.toUpperCase()}
          </button>
        ))}
      </nav>
      <div
        className="debug-drawer-body"
        role="tabpanel"
        id={`debug-drawer-tabpanel-${activeTab}`}
        aria-labelledby={`debug-drawer-tab-${activeTab}`}
      >
        {envelope === null ? (
          <div className="debug-drawer-empty">
            {debugSnapshotRaw === null
              ? "Waiting for first snapshot..."
              : "Snapshot envelope could not be parsed."}
          </div>
        ) : (
          <>
            {activeTab === "profile" && <ProfileTab envelope={envelope} />}
            {activeTab === "dma" && <DmaTab envelope={envelope} />}
            {activeTab === "pio" && <PioTab envelope={envelope} />}
            {activeTab === "cpu" && <CpuTab envelope={envelope} />}
          </>
        )}
      </div>
    </aside>
  );
}

function ProfileTab({ envelope }: { envelope: DebugSnapshotEnvelope }) {
  const entries = Object.entries(envelope.profile ?? {});
  if (entries.length === 0) {
    return <div className="debug-drawer-empty">No profile counters.</div>;
  }
  return (
    <table className="debug-drawer-table">
      <tbody>
        {entries.map(([name, value]) => (
          <tr key={name}>
            <th scope="row">{name}</th>
            <td>{value}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function DmaTab({ envelope }: { envelope: DebugSnapshotEnvelope }) {
  const channels = envelope.dma?.channels ?? [];
  if (channels.length === 0) {
    return (
      <div className="debug-drawer-empty">
        No DMA channels advertised for this board.
      </div>
    );
  }
  return (
    <table className="debug-drawer-table">
      <thead>
        <tr>
          <th>ch</th>
          <th>busy</th>
          <th>en</th>
          <th>trans_count</th>
          <th>read_addr</th>
          <th>write_addr</th>
          <th>ctrl</th>
          <th>remaining</th>
        </tr>
      </thead>
      <tbody>
        {channels.map((ch, i) => (
          <tr key={i}>
            <td>{i}</td>
            <td>{ch.busy ? "1" : "0"}</td>
            <td>{ch.en ? "1" : "0"}</td>
            <td>{ch.trans_count}</td>
            <td>{toHex(ch.read_addr, 8)}</td>
            <td>{toHex(ch.write_addr, 8)}</td>
            <td>{toHex(ch.ctrl, 8)}</td>
            <td>{ch.remaining}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function PioTab({ envelope }: { envelope: DebugSnapshotEnvelope }) {
  const blocks = envelope.pio?.blocks ?? [];
  if (blocks.length === 0) {
    return (
      <div className="debug-drawer-empty">
        No PIO blocks advertised for this board.
      </div>
    );
  }
  return (
    <div className="debug-drawer-pio-blocks">
      {blocks.map((blk, bi) => (
        <div key={bi} className="debug-drawer-pio-block">
          <div className="debug-drawer-pio-block-header">
            PIO{bi} ctrl={toHex(blk.ctrl, 8)} intr={toHex(blk.intr, 8)}
          </div>
          <table className="debug-drawer-table">
            <thead>
              <tr>
                <th>sm</th>
                <th>enabled</th>
                <th>pc</th>
                <th>tx</th>
                <th>rx</th>
                <th>clkdiv</th>
              </tr>
            </thead>
            <tbody>
              {blk.sms.map((sm, si) => (
                <tr key={si}>
                  <td>{si}</td>
                  <td>{sm.enabled ? "1" : "0"}</td>
                  <td>{sm.pc}</td>
                  <td>{sm.tx_level}</td>
                  <td>{sm.rx_level}</td>
                  <td>{toHex(sm.clkdiv, 8)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ))}
    </div>
  );
}

function CpuTab({ envelope }: { envelope: DebugSnapshotEnvelope }) {
  const regs = envelope.cpu?.registers ?? [];
  return (
    <div>
      <div className="debug-drawer-cpu-header">
        <span>arch: {envelope.cpu?.arch_name ?? "?"}</span>
        <span>pc: {toHex(envelope.cpu?.pc_byte_addr ?? 0, 8)}</span>
      </div>
      {regs.length === 0 ? (
        <div className="debug-drawer-empty">No CPU registers exposed.</div>
      ) : (
        <table className="debug-drawer-table">
          <thead>
            <tr>
              <th>name</th>
              <th>value</th>
              <th>width</th>
            </tr>
          </thead>
          <tbody>
            {regs.map((r) => (
              <tr key={r.name}>
                <th scope="row">{r.name}</th>
                <td>{toHex(r.value, widthHexDigits(r.bit_width))}</td>
                <td>{r.bit_width}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

function toHex(value: number, padTo: number): string {
  // Values are u32 or narrower coming from a Rust u32/u16/u8 → JSON Number,
  // so `>>> 0` normalises the sign before formatting.
  return "0x" + (value >>> 0).toString(16).toUpperCase().padStart(padTo, "0");
}

function widthHexDigits(bitWidth: number): number {
  // UI-8 nit (5): generalised `Math.ceil(bitWidth / 4)` so a future
  // 64-bit register (RV64 / AArch64) pads to 16 nibbles automatically
  // once schema_version is bumped and the union in protocol.ts widens.
  // `Math.max(2, ...)` keeps at least the 8-bit AVR two-digit floor
  // even for pathological bit_width values (0 / negative). NaN is not
  // handled here (Math.max(2, NaN) === NaN) — the TS union in
  // protocol.ts keeps NaN unreachable in practice.
  return Math.max(2, Math.ceil(bitWidth / 4));
}
