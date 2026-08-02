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
import { Pico2Board } from "./components/board/Pico2";
import { XiaoBoard } from "./components/board/Xiao";
import { XiaoRp2350Board } from "./components/board/XiaoRp2350";
import { ArduinoUnoBoard } from "./components/board/ArduinoUno";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";
import type { GpioSnapshot, LedRgb } from "./worker/protocol";

interface BoardArtProps {
  board: Board;
  ledOn: boolean | undefined;
  ledRgb: LedRgb | undefined;
  gpio: GpioSnapshot | undefined;
}

/**
 * Board picture + pin overlay for the selected board.
 *
 * UI-9: an exhaustive `switch` rather than a ternary chain with a
 * catch-all. The old chain fell through to the Arduino UNO art for any
 * unrecognised id, so a routing gap showed the wrong board instead of
 * failing visibly, and the Pico 2 deliberately shared the Pico 1 art.
 *
 * WF-A: "exhaustive" was only exhaustive by inspection. A `switch` whose
 * cases happen to cover the union still compiles when the union grows —
 * it just falls off the end and returns `undefined`, which JSX renders
 * as nothing. So a new board reached the workbench as a blank sidebar
 * with a green build. The `never` binding below makes that a type error
 * at the point the `Board` union gains a member.
 */
function BoardArt({ board, ledOn, ledRgb, gpio }: BoardArtProps) {
  switch (board) {
    case "pico":
      return <PicoBoard ledOn={ledOn} gpio={gpio} />;
    case "pico2":
      return <Pico2Board ledOn={ledOn} gpio={gpio} />;
    case "xiao-rp2040":
      return <XiaoBoard ledOn={ledOn} ledRgb={ledRgb} gpio={gpio} />;
    case "arduino-uno":
      return <ArduinoUnoBoard ledOn={ledOn} gpio={gpio} />;
    case "xiao-rp2350":
      // UI-10: the XIAO RP2350 runs firmware now, so it has a picker
      // entry and dedicated art instead of the old `null` placeholder.
      // Its single GP25 user LED goes through `ledOn`, not `ledRgb` —
      // only the RP2040 sibling has three discrete R/G/B dies.
      return <XiaoRp2350Board ledOn={ledOn} gpio={gpio} />;
    default: {
      // Unreachable while the cases above cover `Board`. Assigning the
      // narrowed `board` to `never` is what enforces that: add an id to
      // the union without a case and this line stops compiling.
      const unhandledBoard: never = board;
      void unhandledBoard;
      return null;
    }
  }
}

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
          <BoardArt
            board={board}
            ledOn={emu.ledOn}
            ledRgb={emu.ledRgb}
            gpio={emu.gpio}
          />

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
