import { Logo } from "../components/Logo";
import { Icon } from "../components/Icon";
import type { RefObject, ReactNode } from "react";
import type { Board } from "../wasm";
import { ElfLoader } from "../components/ElfLoader";
import { Controls } from "../components/Controls";
import { StatusBar } from "../components/StatusBar";

import { BoardSelector } from "../components/board/Selector";
import { ShareButton } from "../components/ShareButton";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import type { useSampleLoader } from "../hooks/useSampleLoader";
import type { useSavedState } from "../hooks/useSavedState";
import type { useShareLink } from "../hooks/useShareLink";

function toolbarHint(
  loading: boolean,
  halted: boolean,
  haltReason?: string,
): string {
  if (loading) return "Wait for firmware to finish loading";
  if (halted) {
    const detail = haltReason ? `: ${haltReason}` : "";
    return `Halted${detail}. Reset or load another firmware to continue.`;
  }
  return "Load firmware to enable Run and Step";
}

type TopBarProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "uiState" |
  "fileName" | "loadError" | "loadErrorKind" | "running" |
  "beginFileRead" | "failFileRead" | "loaded" | "wasmReady" |
  "haltReason" | "liveBoot" | "halted" | "tick" |
  "sysClkHz" | "speed" | "targetSpeed" | "run" |
  "pause" | "step" | "reset" | "resetAvailable" |
  "setTargetSpeed" | "bootDrive"
> & Pick<ReturnType<typeof useSampleLoader>,
  "samples" | "loadSelectedSample" | "retry"
> & {
  loadFile: (data:Uint8Array,name:string)=>void;
  copyFile: (data: Uint8Array, name: string) => Promise<unknown>;
  project: ReactNode;
  openProject: (file: File)=>void;
  denied: ReturnType<typeof useEmulatorWorker>["restrictions"];
  board: Board;
  showLoading: boolean;
  loadBusy: boolean;
  linkRomMissing: boolean;
  firmwareInputRef: RefObject<HTMLInputElement | null>;
  onToolbarLoad: () => void;
  onFileChosen: () => void;
  scenarioBusy: boolean;
  onBoardChange: (board: Board) => void;
  onHome?: () => void;
  stopScenario: () => void;
  theme: ReactNode;
  currentSample?: string;
  retrySamples?: () => void;
  onChooseSample: () => void;
  setReadingFile: (reading: boolean) => void;
  runRef: RefObject<HTMLButtonElement | null>;
  retryRef: RefObject<HTMLButtonElement | null>;
  shareRef: RefObject<HTMLButtonElement | null>;
  savedState: ReturnType<typeof useSavedState>;
  onSnapshot: (bytes: Uint8Array) => Promise<void>;
  shareLink: ReturnType<typeof useShareLink>;
};

export function TopBar({
  denied, board, showLoading, loadBusy, linkRomMissing, firmwareInputRef,
  onToolbarLoad, onFileChosen, scenarioBusy, onBoardChange, onHome,
  theme, currentSample, retrySamples, onChooseSample, stopScenario, setReadingFile, runRef,
  retryRef, shareRef, savedState, onSnapshot, shareLink,
  uiState,
  fileName, loadError, loadErrorKind, running,
  beginFileRead, failFileRead, loaded, wasmReady,
  haltReason, liveBoot, halted, tick,
  sysClkHz, speed, targetSpeed, run,
  pause, step, reset, resetAvailable,
  setTargetSpeed, samples, loadSelectedSample, loadFile, project, openProject,
  retry, bootDrive, copyFile,
}: TopBarProps) {
  return (
    <>
      <div
        className="workbench-toolbar"
        role="group"
        aria-label="Emulator controls"
      >
        <h1 aria-label="mimop">{onHome
          ? <a href={import.meta.env.BASE_URL} aria-label="mimop start page" title="Start page" onClick={event => {
              if (event.ctrlKey || event.metaKey || event.shiftKey) return;
              event.preventDefault();
              onHome();
            }}><Logo /></a>
          : <Logo />}</h1>
        <div className="toolbar-setup">
          {project}
          <BoardSelector
            board={board}
            onChange={onBoardChange}
            disabled={!!denied.firmware || !wasmReady || scenarioBusy || loadBusy}
          />
          <div className="firmware-field">
            <button disabled={!!denied.firmware} aria-description={denied.firmware} className="firmware-picker" aria-label="Firmware" popoverTarget="firmware-menu">
              <Icon name="down" />
              <small>Firmware</small><span className="elf-file-name">{fileName ?? "None"}</span>
            </button>
            <ElfLoader popover onProject={openProject}
              onSnapshot={onSnapshot}
              inputRef={firmwareInputRef}
              retryRef={retryRef}
              samples={samples}
              currentSample={currentSample}
              retrySamples={retrySamples}
              onLoadSample={async (sample) => {
                onChooseSample();
                await loadSelectedSample(sample);
              }}
              onOpenFile={onToolbarLoad}
              onFileChosen={onFileChosen}
              state={uiState}
              fileName={fileName}
              loadError={loadError}
              loadErrorKind={loadErrorKind}
              disabled={!!denied.firmware || !wasmReady || scenarioBusy || loadBusy || !!linkRomMissing}
              disabledReason={denied.firmware ?? (scenarioBusy ? "Stop the scenario to load other firmware" : linkRomMissing ? "Select the boot ROM first" : undefined)}
              loadInProgress={loadBusy}
              onBeginRead={beginFileRead}
              onReadingChange={setReadingFile}
              onLoad={loadFile}
              drive={bootDrive}
              onCopy={copyFile}
              onReadError={failFileRead}
              onRetry={retry}
            />
          </div>
          <div className="boot-status">
            <StatusBar state={showLoading ? "loading" : uiState} haltReason={haltReason} />
            {liveBoot.mode === "rom-flash" && <span className="boot-badge">ROM boot ({liveBoot.stepping})</span>}
            {liveBoot.mmio === "lenient" && <span className="boot-badge">lenient MMIO</span>}
          </div>
        </div>
        <div className="toolbar-run">
          <Controls
            runReason={denied.run} speedReason={denied.speed}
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
          />
          {scenarioBusy && <button disabled={!!denied.scenarios} aria-description={denied.scenarios} className="stop" onClick={stopScenario}>Stop scenario</button>}
          {theme}
          <button className="settings" aria-label="Settings" title="Settings"
            onClick={() => document.querySelector<HTMLDialogElement>("#settings")?.showModal()}><Icon name="settings" /></button>
          <button className="share" aria-label="Share" ref={shareRef} popoverTarget="share-menu"><Icon name="share" /><span> Share</span></button>
          <div className="popup" id="share-menu" popover="auto">
            <ShareButton {...shareLink} downloadState={savedState.save} />
          </div>
        </div>
        {(!loaded || halted || loadBusy) && (
          <p
            id="run-step-hint"
            className="toolbar-hint visually-hidden"
          >
            {toolbarHint(loadBusy, halted, haltReason)}
          </p>
        )}
      </div>
    </>
  );
}
