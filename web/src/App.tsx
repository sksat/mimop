import { useState, useCallback } from "react";
import "./styles/workbench.css";
import type { Board } from "./wasm";
import { getBoardInfo, loadSavedBoard, saveBoard } from "./boards";
import { ElfLoader } from "./components/ElfLoader";
import { Controls } from "./components/Controls";
import { UartTerminal } from "./components/UartTerminal";
import { StatusBar } from "./components/StatusBar";
import { DebugDrawer } from "./components/DebugDrawer";
import { BoardSelector } from "./components/board/Selector";
import { PicoBoard } from "./components/board/Pico";
import { XiaoBoard } from "./components/board/Xiao";
import { ArduinoUnoBoard } from "./components/board/ArduinoUno";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";

function Workbench({ board }: { board: Board }) {
  const emu = useEmulatorWorker(board);
  const [debugDrawerOpen, setDebugDrawerOpen] = useState(false);

  if (!emu.wasmReady) {
    return <div className="loading-screen">Initializing emulator</div>;
  }

  return (
    <>
      <StatusBar
        board={getBoardInfo(board).displayName}
        halted={emu.halted}
        haltReason={emu.haltReason}
        running={emu.running}
        error={emu.error}
      />

      <DebugDrawer
        open={debugDrawerOpen}
        onClose={() => setDebugDrawerOpen(false)}
        debugSnapshotRaw={emu.debugSnapshotRaw}
        subscribeDebugSnapshot={emu.subscribeDebugSnapshot}
        unsubscribeDebugSnapshot={emu.unsubscribeDebugSnapshot}
      />

      <div className="workbench-main" data-drawer-open={debugDrawerOpen}>
        <div className="workbench-sidebar">
          {/* Pico 2 reuses the Pico art for now (near-identical layout,
              LED in the same spot) — dedicated SVG is a follow-up. */}
          {board === "pico" || board === "pico2" ? (
            <PicoBoard ledOn={emu.ledOn} gpio={emu.gpio} />
          ) : board === "xiao-rp2040" ? (
            <XiaoBoard ledOn={emu.ledOn} ledRgb={emu.ledRgb} gpio={emu.gpio} />
          ) : (
            <ArduinoUnoBoard ledOn={emu.ledOn} gpio={emu.gpio} />
          )}

          <div className="panel">
            <div className="panel-label">Load Firmware</div>
            <ElfLoader onLoad={emu.loadElf} disabled={emu.running} />
          </div>
        </div>

        <div className="workbench-controls">
          <Controls
            running={emu.running}
            loaded={emu.loaded}
            halted={emu.halted}
            tick={emu.tick}
            sysClkHz={emu.sysClkHz}
            speed={emu.speed}
            targetSpeed={emu.targetSpeed}
            onRun={emu.run}
            onPause={emu.pause}
            onStep={emu.step}
            onSetTargetSpeed={emu.setTargetSpeed}
            debugDrawerOpen={debugDrawerOpen}
            onToggleDebugDrawer={() => setDebugDrawerOpen((v) => !v)}
          />

          <div className="uart-container">
            {/*
              UI-7: UART0 gets the RX input (device sees keystrokes as
              incoming bytes via `push_uart_rx`). RTT / defmt terminals
              are host-side observation only — the device has no
              symmetric receive path, so we deliberately do not pass
              `onSend`.
            */}
            <UartTerminal
              output={emu.uartOutput}
              onSend={(data) => emu.pushUartRx(0, data)}
            />
            {emu.rttOutput && (
              <UartTerminal
                output={emu.rttOutput}
                label={emu.hasDefmt ? "defmt Output" : "RTT Output"}
              />
            )}
            {emu.warning && (
              <div className="warning-banner" role="status">
                <span className="warning-banner-text">{emu.warning}</span>
                <button
                  type="button"
                  className="warning-banner-dismiss"
                  aria-label="Dismiss warning"
                  onClick={emu.dismissWarning}
                >
                  ×
                </button>
              </div>
            )}
          </div>
        </div>
      </div>
    </>
  );
}

export default function App() {
  const [board, setBoard] = useState<Board>(loadSavedBoard);

  const handleBoardChange = useCallback((newBoard: Board) => {
    saveBoard(newBoard);
    setBoard(newBoard);
  }, []);

  return (
    <div className="workbench">
      <div className="workbench-header">
        <h1 className="workbench-title">
          <span aria-hidden="true">&gt;</span> essiun
        </h1>
        <BoardSelector
          board={board}
          onChange={handleBoardChange}
          disabled={false}
        />
      </div>

      <Workbench key={board} board={board} />
    </div>
  );
}
