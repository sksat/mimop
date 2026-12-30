import { Icon } from "../components/Icon";
import { useRef, useState, type ReactNode } from "react";
import { DebugDrawer, type DebugTab } from "../components/DebugDrawer";
import { MemoryMap } from "../components/MemoryMap";
import type { Board } from "../wasm";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";

const tabs: Record<string, DebugTab[]> = {
  CPU: ["cpu", "profile"], Peripherals: ["dma", "pio"],
};
export type View = "Board" | "Terminal" | "CPU" | "Memory" | "Peripherals" | "Scenario";

const initialHeights: Partial<Record<View, number>> = { Memory: 460, Peripherals: 520, Scenario: 620 };
const heightKey = (view: View) => `mimop-tool-height-${view}`;
function savedHeight(view: View) {
  const initial = initialHeights[view] ?? 320;
  try {
    return Number(localStorage.getItem(heightKey(view))) || initial;
  } catch { return initial; }
}
/** Leaves the terminal readable below the tool. */
const maxHeight = () => Math.max(160, window.innerHeight - 270);

export function Dock({ emu, board, view, select, children, terminal }: {
  emu: ReturnType<typeof useEmulatorWorker>;
  board: Board;
  view: View;
  select: (view: View) => void;
  children: ReactNode;
  terminal: ReactNode;
}) {
  const [heights, setHeights] = useState<Partial<Record<View, number>>>({});
  const height = Math.min(heights[view] ?? savedHeight(view), maxHeight());
  const toolbar = useRef<HTMLElement>(null);
  const active = view !== "Board" && view !== "Terminal";
  const close = () => {
    toolbar.current?.querySelector<HTMLButtonElement>('[aria-pressed="true"]')?.focus();
    select("Board");
  };
  function resize(value: number) {
    const next = Math.max(160, Math.min(value, maxHeight()));
    setHeights(old => ({ ...old, [view]: next }));
    try { localStorage.setItem(heightKey(view), String(next)); } catch { /* Optional preference. */ }
  }
  return <aside className="dock" data-active={active}>
    <nav ref={toolbar} aria-label="Tools">
      {(["Board", "Terminal", "CPU", "Memory", "Peripherals", "Scenario"] as const).map(name =>
        <button key={name} className={name === "Board" || name === "Terminal" ? "mobile" : ""}
          aria-pressed={view === name}
          onClick={() => select(name === view ? "Board" : name)}>{name}</button>)}
    </nav>
    <div className="tool" hidden={!active} style={{ height: height - 42 }}
      onKeyDown={event => {
        if (event.key === "Escape" && !event.defaultPrevented && (view === "Scenario" || view === "Memory")) close();
      }}>
      {tabs[view] && <DebugDrawer key={view} tabs={tabs[view]} open onClose={close}
        debugSnapshotRaw={emu.debugSnapshotRaw}
        subscribeDebugSnapshot={emu.subscribeDebugSnapshot}
        unsubscribeDebugSnapshot={emu.unsubscribeDebugSnapshot} />}
      {(view === "Scenario" || view === "Memory") && <button autoFocus className="scenario-close" onClick={close}
        aria-label={`Close ${view.toLowerCase()}`}><Icon name="close" /></button>}
      {view === "Memory" && <MemoryMap board={board} parts={emu.memoryParts} debugSnapshotRaw={emu.debugSnapshotRaw}
        subscribe={emu.subscribeDebugSnapshot} unsubscribe={emu.unsubscribeDebugSnapshot} />}
      {children}
    </div>
    {active && <div role="separator" tabIndex={0} aria-label="Tool height" aria-valuenow={height} aria-valuemin={160} aria-valuemax={maxHeight()}
      onKeyDown={e => {
        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
          e.preventDefault();
          resize(height + (e.key === "ArrowDown" ? 16 : -16));
        }
      }}
      onPointerDown={e => e.currentTarget.setPointerCapture(e.pointerId)}
      onPointerMove={e => {
        if (e.currentTarget.hasPointerCapture(e.pointerId)) {
          resize(e.clientY - toolbar.current!.getBoundingClientRect().top);
        }
      }} />}
    {terminal}
  </aside>;
}
