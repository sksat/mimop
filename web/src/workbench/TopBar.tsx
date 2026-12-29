import type { Dispatch, RefObject, SetStateAction } from "react";
import type { Board } from "../wasm";
import { ElfLoader } from "../components/ElfLoader";
import { Controls } from "../components/Controls";
import { StatusBar } from "../components/StatusBar";
import { DebugDrawer } from "../components/DebugDrawer";
import { BoardSelector } from "../components/board/Selector";
import { ShareButton } from "../components/ShareButton";
import { StateControls } from "../components/StateControls";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import type { useSampleLoader } from "../hooks/useSampleLoader";
import type { useSavedState } from "../hooks/useSavedState";
import type { useShareLink } from "../hooks/useShareLink";

function toolbarHint(
  running: boolean,
  loading: boolean,
  halted: boolean,
  haltReason?: string,
): string {
  if (running) return "Pause the emulator to load other firmware";
  if (loading) return "Wait for firmware to finish loading";
  if (halted) {
    const detail = haltReason ? `: ${haltReason}` : "";
    return `Halted${detail}. Reset or load another firmware to continue.`;
  }
  return "Load firmware to enable Run and Step";
}

type TopBarProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "debugSnapshotRaw" | "subscribeDebugSnapshot" | "unsubscribeDebugSnapshot" | "uiState" |
  "fileName" | "loadError" | "loadErrorKind" | "running" |
  "beginFileRead" | "failFileRead" | "loaded" | "wasmReady" |
  "haltReason" | "liveBoot" | "halted" | "tick" |
  "sysClkHz" | "speed" | "targetSpeed" | "run" |
  "pause" | "step" | "reset" | "resetAvailable" |
  "setTargetSpeed"
> & Pick<ReturnType<typeof useSampleLoader>,
  "samples" | "loadSelectedSample" | "loadFile" | "retry"
> & {
  board: Board;
  loadBusy: boolean;
  linkRomMissing: boolean;
  firmwareInputRef: RefObject<HTMLInputElement | null>;
  onToolbarLoad: () => void;
  onFileChosen: () => void;
  scenarioBusy: boolean;
  onBoardChange: (board: Board) => void;
  debugDrawerOpen: boolean;
  setDebugDrawerOpen: Dispatch<SetStateAction<boolean>>;
  setReadingFile: (reading: boolean) => void;
  runRef: RefObject<HTMLButtonElement | null>;
  retryRef: RefObject<HTMLButtonElement | null>;
  shareRef: RefObject<HTMLButtonElement | null>;
  savedState: ReturnType<typeof useSavedState>;
  shareLink: ReturnType<typeof useShareLink>;
};

export function TopBar({
  board, loadBusy, linkRomMissing, firmwareInputRef,
  onToolbarLoad, onFileChosen, scenarioBusy, onBoardChange,
  debugDrawerOpen, setDebugDrawerOpen, setReadingFile, runRef,
  retryRef, shareRef, savedState, shareLink,
  debugSnapshotRaw, subscribeDebugSnapshot, unsubscribeDebugSnapshot, uiState,
  fileName, loadError, loadErrorKind, running,
  beginFileRead, failFileRead, loaded, wasmReady,
  haltReason, liveBoot, halted, tick,
  sysClkHz, speed, targetSpeed, run,
  pause, step, reset, resetAvailable,
  setTargetSpeed, samples, loadSelectedSample, loadFile,
  retry,
}: TopBarProps) {
  return (
    <>
      <DebugDrawer
        open={debugDrawerOpen}
        onClose={() => setDebugDrawerOpen(false)}
        debugSnapshotRaw={debugSnapshotRaw}
        subscribeDebugSnapshot={subscribeDebugSnapshot}
        unsubscribeDebugSnapshot={unsubscribeDebugSnapshot}
      />

      <div
        className="workbench-toolbar"
        role="group"
        aria-label="Emulator controls"
      >
        <div className="toolbar-setup">
          <BoardSelector
            board={board}
            onChange={onBoardChange}
            disabled={scenarioBusy}
          />
          <div className="firmware-field">
            <span className="firmware-label">Firmware</span>
            <ElfLoader
              inputRef={firmwareInputRef}
              retryRef={retryRef}
              samples={samples}
              onLoadSample={async (sample) => {
                onToolbarLoad();
                await loadSelectedSample(sample);
              }}
              onOpenFile={onToolbarLoad}
              onFileChosen={onFileChosen}
              state={uiState}
              fileName={fileName}
              loadError={loadError}
              loadErrorKind={loadErrorKind}
              disabled={running || scenarioBusy || loadBusy || !!linkRomMissing}
              loadInProgress={loadBusy}
              onBeginRead={beginFileRead}
              onReadingChange={setReadingFile}
              onLoad={loadFile}
              onReadError={failFileRead}
              onRetry={retry}
            />
          </div>
          <StateControls loaded={loaded} wasmReady={wasmReady} running={running} scenarioRunning={scenarioBusy} loadInProgress={loadBusy} state={savedState} />
          <div className="boot-status">
            <StatusBar state={uiState} haltReason={haltReason} />
            {liveBoot.mode === "rom-flash" && <span className="boot-badge">ROM boot ({liveBoot.stepping})</span>}
            {liveBoot.mmio === "lenient" && <span className="boot-badge">lenient MMIO</span>}
          </div>
        </div>
        <div className="toolbar-run">
          <Controls
            runRef={runRef}
            showHint={false}
            running={running}
            scenarioRunning={scenarioBusy}
            loaded={loaded && !linkRomMissing}
            halted={halted}
            haltReason={haltReason}
            tick={tick}
            sysClkHz={sysClkHz}
            speed={speed}
            targetSpeed={targetSpeed}
            onRun={run}
            onPause={pause}
            onStep={step}
            onReset={reset}
            resetAvailable={resetAvailable}
            loadInProgress={loadBusy}
            onSetTargetSpeed={setTargetSpeed}
            debugDrawerOpen={debugDrawerOpen}
            onToggleDebugDrawer={() => setDebugDrawerOpen((v) => !v)}
          />
          <ShareButton {...shareLink} downloadState={savedState.save} buttonRef={shareRef} />
        </div>
        {(!loaded || halted || running || loadBusy) && (
          <p
            id={
              !loaded || halted || loadBusy
                ? "run-step-hint"
                : undefined
            }
            className="toolbar-hint"
          >
            {toolbarHint(running, loadBusy, halted, haltReason)}
          </p>
        )}
      </div>
    </>
  );
}
