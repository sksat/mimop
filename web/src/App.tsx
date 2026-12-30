import {ConnectedComponents} from "./connected/ConnectedComponents";
import type { View as BoardView } from "./workbench/boardView";
import { BoardViewport } from "./workbench/BoardViewport";
import { Icon } from "./components/Icon";
import { SpeedPicker } from "./components/Controls";
import { ThemePicker } from "./components/ThemePicker";
import { Timeline } from "./workbench/Timeline";
import { Dock, type View } from "./workbench/Dock";
import { Welcome } from "./workbench/Welcome";
import { RecordedInputs } from "./components/RecordedInputs";
import { ScenarioPanel } from "./components/scenario/ScenarioPanel";
import { Components } from "./components/Components";
import { BootMmioSettings } from "./components/BootMmioSettings";

import { useSyncExternalStore, useState, useCallback, useEffect, useMemo, useRef } from "react";
import "./styles/workbench.css";
import "./styles/layout.css";
import type { Board } from "./wasm";
import {
  initialBoard,
  saveBoard,
  showBoardInUrl,
} from "./boards";
import { analogLevels, drivenPins, initialRecording } from "./recording/log";
import type { BoardInputProps } from "./components/board/pinInput";
import { analogByPin, analogPins } from "./components/board/adcInput";
import { useScenarioDraft } from "./hooks/useScenarioDraft";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";
import { useSampleLoader } from "./hooks/useSampleLoader";
import { useShareLink } from "./hooks/useShareLink";
import { useIncomingShare } from "./hooks/useIncomingShare";
import { useApplySharedState } from "./hooks/useApplySharedState";
import { SnapshotError } from "./components/SnapshotError";
import { useSavedState } from "./hooks/useSavedState";
import type { SharedState } from "./share/link";
import { useBootSettings, type BootSession } from "./hooks/useBootSettings";
import { useSharedBootGate } from "./hooks/useSharedBootGate";
import { BoardArea } from "./workbench/BoardArea";
import { TopBar } from "./workbench/TopBar";
import { TerminalPanel } from "./workbench/TerminalPanel";
import { Notices, RuntimeNotices } from "./workbench/Notices";

const phone = window.matchMedia?.("(max-width: 899px)");
function watchPhone(notify: () => void) {
  phone?.addEventListener("change", notify);
  return () => phone?.removeEventListener("change", notify);
}

function Workbench({
  boardViews,
  board: requestedBoard,
  onBoardChange, takePendingSnapshot,
  incomingShare,
  incomingError,
  onDismissIncomingError,
  bootSession, pendingLink,
}: {
  board: Board;
  onBoardChange: (board: Board, snapshot?: Uint8Array) => void;
  takePendingSnapshot: () => Uint8Array | undefined;
  boardViews: Map<string, BoardView>;
  incomingShare?: SharedState;
  incomingError?: string;
  onDismissIncomingError: () => void;
  bootSession: BootSession;
  pendingLink: boolean;
}) {
  const emu = useEmulatorWorker(requestedBoard, bootSession, pendingLink);
  const denied = emu.restrictions ?? {};
  const board = emu.board ?? requestedBoard;
  const [reserveNotice] = useState(Boolean(pendingLink || incomingShare || incomingError));
  const initializing = pendingLink || !emu.wasmReady;
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!initializing) return;
    const timer = setTimeout(() => setSlow(true), 350);
    return () => clearTimeout(timer);
  }, [initializing]);
  const { incomingToApply, romMissing: linkRomMissing, requiredRom, mismatch: linkRomMismatch, bootDirect, componentsRejected: linkComponentsRejected } = useSharedBootGate(incomingShare, emu, bootSession);
  const [romFileError, setRomFileError] = useState<string | null>(null);
  const [readingFile, setReadingFile] = useState(false);
  const [scenarioOpenRequest, setScenarioOpenRequest] = useState(0);
  const {
    source: scenarioSource,
    setSource: setScenarioSource,
    showShared,
    touched: scenarioTouched,
    markTouched,
    busy: scenarioBusy,
  } = useScenarioDraft(board, emu.scenario?.status);
  const loadBusy = emu.loadInProgress || readingFile;
  const settingsControls = {
    running: emu.running,
    busy: loadBusy || scenarioBusy || !emu.bootConfigReady || emu.bootSettingBusy,
    disabledReason: emu.loaded && !emu.resetAvailable ? "Attach firmware before changing settings after a snapshot restore" : undefined,
  };
  const recordingAnalog = emu.recording?.analog;
  const analog = useMemo(() => analogLevels({ analog: recordingAnalog ?? {} }), [recordingAnalog]);
  const appliedAnalogByPin = useMemo(() => analogByPin(board, emu.inputCaps, analog), [board, emu.inputCaps, analog]);
  const sendBoardInput = emu.sendBoardInput;
  const onButton = useCallback((name: string, pressed: boolean) => {
    sendBoardInput({ kind: "button", name, pressed });
  }, [sendBoardInput]);
  const boardInput: BoardInputProps = {
    enabled: !denied.input && emu.wasmReady && !scenarioBusy,
    disabledReason: denied.input ?? (scenarioBusy ? "Pins are locked while a scenario runs" : !emu.wasmReady ? "Wait for the emulator to load" : undefined),
    driven: drivenPins(emu.recording ?? initialRecording()),
    analog,
    analogByPin: appliedAnalogByPin,
    analogPins: analogPins(board, emu.inputCaps),
    pending: emu.pendingDrives,
    pendingAnalog: emu.pendingAnalog,
    caps: emu.inputCaps,
    onDrive: (pin, level) => emu.sendBoardInput({ kind: "gpio", pin, level }),
    onAnalog: (channel, millivolts) => emu.sendBoardInput({ kind: "adc", channel, millivolts }),
    onReset: () => emu.sendBoardInput({ kind: "reset" }),
    onButton,
  };
  const [view, setView] = useState<View>(incomingShare?.scn !== undefined ? "Scenario" : "Board");
  const openRecordedScenario = useCallback((source: string) => {
    document.querySelector(".recorded-inputs details")?.removeAttribute("open");
    setView("Scenario");
    showShared(source);
    setScenarioOpenRequest((n) => n + 1);
  }, [showShared]);

  const firmwareInputRef = useRef<HTMLInputElement>(null);
  const runRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const shareRef = useRef<HTMLButtonElement>(null);
  const [welcome, setWelcome] = useState(() =>
    board === "pico" && !location.search && !location.hash && !incomingShare && !incomingError);
  const startBlink = useRef(false);
  const focusAfterEmptyLoad = useRef(false);
  const emptyFileChooser = useRef(false);
  const draftRef = useRef(scenarioSource);
  useEffect(()=>{draftRef.current=scenarioSource;},[scenarioSource]);
  const [projectSeed,setProjectSeed] = useState("0");
  const sampleLoader = useSampleLoader(board, {...emu, components: emu.bootConfig.components}, draft=>{
    if (!draftRef.current || draftRef.current===draft || window.confirm("Replace the scenario draft with the sample scenario?")) showShared(draft);
  }, incomingShare?.layout, (draft,seed)=>{showShared(draft);setProjectSeed(seed);});
  const { arrangement } = sampleLoader;
  const savedState = useSavedState(board, emu.saveState, emu.restoreState, emu.bootConfig.bootRom?.sha256, !denied.saveState && !loadBusy && !emu.running && !scenarioBusy, onBoardChange);
  const { load: loadSnapshot } = savedState;
  useEffect(() => {
    if (initializing) return;
    const bytes = takePendingSnapshot();
    if (bytes) void loadSnapshot(bytes);
  }, [initializing, takePendingSnapshot, loadSnapshot]);
  const shareLink = useShareLink({
    arrangement,
    board,
    source: sampleLoader.source,
    loaded: emu.loaded,
    fileName: emu.fileName,
    targetSpeed: emu.targetSpeed,
    scenarioSource,
    scenarioTouched,
    analog: boardInput.analog,
    running: emu.running,
    scenarioRunning: scenarioBusy,
    saveState: !denied.saveState && emu.wasmReady && !loadBusy ? emu.saveState : undefined,
    liveBoot: emu.liveBoot,
    bootConfig: emu.bootConfig,
  });
  const shared = useApplySharedState(incomingToApply, emu, sampleLoader, showShared);
  const run = emu.run;
  useEffect(() => {
    if (startBlink.current) {
      if (emu.uiState === "ready") {
        startBlink.current = false;
        run();
        return;
      }
      if (emu.uiState === "load-failed" || emu.sampleError) startBlink.current = false;
    }
    if (!focusAfterEmptyLoad.current) return;
    if (emu.uiState === "ready" || emu.uiState === "running") {
      focusAfterEmptyLoad.current = false;
      runRef.current?.focus();
    } else if (emu.uiState === "load-failed") {
      focusAfterEmptyLoad.current = false;
      retryRef.current?.focus();
    }
  }, [emu.uiState, emu.sampleError, run]);

  const isPhone = useSyncExternalStore(watchPhone, () => phone?.matches ?? false);
  const licenses = licensesUrl();
  const { samples, samplesError, retrySamples, loadSelectedSample, source } = sampleLoader;
  const { uiState, running, bootConfig, liveBoot, mmioWarnings, bootNotice, setMmioPolicy,
    setBootRom, clearBootRom, busDevices, setComponents, capture, clearCapture,
    pendingEthernet, recording, sysClkHz, tick, scenario,
    loaded, resetAvailable, runScenario, compileScenario, requestScenarioTypes } = emu;
  const currentSample = source?.kind === "sample" && source.sample.file === emu.fileName
    ? source.sample.id : undefined;
  const inputEnabled = boardInput.enabled;
  const buttons = emu.inputCaps?.buttons ?? [];
  const openShared = incomingShare?.scn !== undefined;
  const storedRom = bootSession.rom?.info;
  const ethernet = emu.inputCaps?.ethernet;
  const plugged = !!ethernet && recording.ethernet;
  const onChooseFile = () => {
    emptyFileChooser.current = true;
    firmwareInputRef.current?.click();
  };
  const onChooseSample = () => {
    savedState.dismissError();
    emptyFileChooser.current = false;
    focusAfterEmptyLoad.current = !loaded;
    setWelcome(false);
    document.getElementById("firmware-menu")?.hidePopover?.();
  };

  const showWelcome = !denied.firmware && welcome && uiState === "no-firmware";
  return (
    <div className="workbench" inert={initializing && !showWelcome}>
      <div style={{ display: "contents" }} inert={initializing}>
        <TopBar
          denied={denied}
          theme={!isPhone && <ThemePicker />}
          board={board}
          loadBusy={loadBusy}
          linkRomMissing={linkRomMissing}
          firmwareInputRef={firmwareInputRef}
          onToolbarLoad={() => {
            if (welcome && uiState === "no-firmware") setWelcome(false);
            document.getElementById("firmware-menu")?.hidePopover?.();
            emptyFileChooser.current = false;
          }}
          onFileChosen={() => {
            if (emptyFileChooser.current) focusAfterEmptyLoad.current = true;
            document.getElementById("firmware-menu")?.hidePopover?.();
            emptyFileChooser.current = false;
          }}
          scenarioBusy={scenarioBusy}
          onBoardChange={onBoardChange}
          stopScenario={emu.stopScenario}
          setReadingFile={setReadingFile}
          runRef={runRef}
          retryRef={retryRef}
          shareRef={shareRef}
          savedState={savedState}
          onSnapshot={(bytes) => {
            emu.finishFileRead();
            return loadSnapshot(bytes);
          }}
          shareLink={shareLink}
          uiState={emu.uiState}
          showLoading={initializing && slow}
          fileName={emu.fileName}
          loadError={emu.loadError}
          loadErrorKind={emu.loadErrorKind}
          running={emu.running}
          beginFileRead={() => {
            if (!emu.beginFileRead()) return false;
            savedState.dismissError();
            return true;
          }}
          failFileRead={emu.failFileRead}
          loaded={emu.loaded}
          wasmReady={emu.wasmReady}
          haltReason={emu.haltReason}
          liveBoot={emu.liveBoot}
          halted={emu.halted}
          tick={emu.tick}
          sysClkHz={emu.sysClkHz}
          speed={emu.speed}
          targetSpeed={emu.targetSpeed}
          run={() => {
            if (incomingError) onDismissIncomingError();
            if (incomingShare) shared.dismiss();
            run();
          }}
          pause={emu.pause}
          step={emu.step}
          reset={emu.reset}
          resetAvailable={emu.resetAvailable}
          setTargetSpeed={emu.setTargetSpeed}
          samples={sampleLoader.samples}
          loadSelectedSample={sampleLoader.loadSelectedSample}
          loadFile={sampleLoader.openFile}
          saveProject={source && loaded && !loadBusy && !running ? async () => {
            const {downloadProject} = await import("./projectFiles");
            await downloadProject(board,source,emu.bootConfig.components,arrangement,scenarioSource,projectSeed);
          } : undefined}
          retry={sampleLoader.retry}
          currentSample={sampleLoader.pendingSampleId ?? currentSample}
          retrySamples={samplesError ? retrySamples : undefined}
          onChooseSample={onChooseSample}
        />
        {savedState.error && <SnapshotError state={savedState} selectRom={emu.setBootRomForRestore} />}
        <dialog id="settings" aria-label="Settings">
          <form method="dialog"><button aria-label="Close settings"><Icon name="close" /></button></form>
          <h2>Settings</h2>
          {isPhone && <ThemePicker />}
          <SpeedPicker speedReason={denied.speed} targetSpeed={emu.targetSpeed} onSetTargetSpeed={emu.setTargetSpeed} />
          <BootMmioSettings
            board={board} config={bootConfig} live={liveBoot} storedRom={storedRom}
            {...settingsControls} disabledReason={denied.boot ?? settingsControls.disabledReason} warnings={mmioWarnings} notice={bootNotice}
            onMmio={setMmioPolicy} onRom={setBootRom} onDirect={clearBootRom}
          />
          <nav className="workbench-links" aria-label="Project links">
            <a href={SOURCE_URL} target="_blank" rel="noreferrer">
              Source
            </a>
            {licenses && (
              <a href={licenses} target="_blank" rel="noreferrer">
                Licenses
              </a>
            )}
          </nav>
        </dialog>
        <section className="timeline" aria-label="Timeline">
          <Timeline tick={tick} sysClkHz={sysClkHz} terminals={emu.terminals} entries={recording?.entries ?? []} />
          <RecordedInputs
            board={board}
            recording={recording ?? initialRecording()}
            sysClkHz={sysClkHz}
            endTick={tick}
            buttons={buttons}
            enabled={inputEnabled} disabledReason={denied.input}
            running={running}
            onButton={onButton}
            onOpenScenario={scenario ? openRecordedScenario : undefined}
            liveBoot={liveBoot}
          />
        </section>
      </div>
      <main className="workbench-main" data-view={view}>
        <section className="board-surface" data-linked={reserveNotice}>
          <div className="notices">
            <Notices
              board={board}
              loadBusy={loadBusy}
              linkRomMissing={linkRomMissing}
              incomingError={incomingError}
              onDismissIncomingError={onDismissIncomingError}
              shareRef={shareRef}
              shared={shared}
              linkComponentsRejected={linkComponentsRejected}
              requiredRom={requiredRom}
              linkRomMismatch={linkRomMismatch}
              bootDirect={bootDirect}
              romFileError={romFileError}
              setRomFileError={setRomFileError}
              setBootRomForRestore={emu.setBootRomForRestore}
              bootSettingBusy={emu.bootSettingBusy}
              setBootRom={emu.setBootRom}
              sampleError={emu.sampleError}
              dismissSampleError={emu.dismissSampleError}
              retry={sampleLoader.retry}
            />
            <RuntimeNotices
              error={emu.error}
              dismissError={emu.dismissError}
              warning={emu.warning}
              dismissWarning={emu.dismissWarning}
            />
          </div>
          <button disabled={!!denied.wiring || !busDevices.supported} aria-description={denied.wiring} className="connect" popoverTarget="connections"><Icon name="connect" /> <span>Add component</span></button>
          <div id="connections" className="popup" popover="auto">
            <Components board={board} caps={emu.inputCaps} {...settingsControls} disabledReason={denied.wiring ?? settingsControls.disabledReason} {...busDevices} specs={bootConfig.components} onChange={setComponents} />
          </div>
          {showWelcome && <Welcome initializing={initializing} failed={samplesError} samples={samples} busy={loadBusy}
            start={sample => {
              onChooseSample();
              startBlink.current = true;
              void loadSelectedSample(sample);
            }}
            chooseFile={onChooseFile}
            chooseBoard={() => {
              setWelcome(false);
              requestAnimationFrame(() => document.getElementById("board-select")?.click());
            }}
          />}
          <BoardViewport views={boardViews} arrangement={arrangement} board={board} inactive={showWelcome}>
            <BoardArea
              key={board}
              ethernet={ethernet ? {
                board, capture, plugged, pending: pendingEthernet, linkMbps: emu.linkMbps,
                disabledReason: denied.input ?? (scenarioBusy ? "Cable locked while a scenario runs" : !inputEnabled ? "Wait for the emulator to load" : undefined),
                onClear: clearCapture,
                onCable: plugged => sendBoardInput({ kind: "ethernet", plugged }),
              } : undefined}
              board={board}
              input={boardInput}
              specs={emu.bootConfig.components}
              devices={emu.busDevices.devices}
              ledOn={emu.ledOn}
              ledRgb={emu.ledRgb}
              ledMask={emu.ledMask}
              gpio={emu.gpio}
            />
            <ConnectedComponents board={board} devices={emu.busDevices.devices} config={emu.bootConfig} canvas={emu.canvas} input={boardInput} running={emu.running}
              layout={{at:arrangement.at, view: arrangement.only ? "components" : undefined, id:sampleLoader.source?.kind === "sample" ? sampleLoader.source.sample.id : undefined}}/>
          </BoardViewport>
        </section>
        <div style={{ display: "contents" }} inert={initializing}>
          <Dock board={board} view={view} select={setView} emu={emu} terminal={
            <TerminalPanel inputReason={denied.input} key={emu.loadId}
              board={board}
              scenarioBusy={scenarioBusy}
              pushUartRx={emu.pushUartRx}
              terminals={emu.terminals}
              rttAvailable={emu.rttAvailable}
              mobileOpen={isPhone ? view === "Terminal" : undefined}
            />
          }>
            {denied.scenarios ? <p>{denied.scenarios}</p> : scenario && <ScenarioPanel active={view === "Scenario"}
              board={board}
              projectSeed={projectSeed} onSeed={setProjectSeed}
              source={scenarioSource}
              onSourceChange={setScenarioSource}
              openShared={openShared}
              openRequest={scenarioOpenRequest}
              samples={samples}
              loadedSampleId={source?.kind === "sample" ? source.sample.id : undefined}
              loadSample={loadSelectedSample} firmwareReason={denied.firmware}
              loaded={loaded && resetAvailable}
              running={running}
              sysClkHz={sysClkHz}
              tick={tick}
              scenario={scenario}
              runScenario={(source, options) => { markTouched(); runScenario(source, options); }}
              compileScenario={compileScenario}
              requestScenarioTypes={requestScenarioTypes}
            />}
          </Dock>
        </div>
      </main>
    </div>
  );
}

/** mimop is MPL-2.0; the source of this build is the public repository. */
const SOURCE_URL = "https://github.com/sksat/mimop";
/**
 * Notices of the third-party code in this bundle (Rust crates in the wasm,
 * npm packages), or `undefined` when this build does not ship them. A build
 * that writes the file into `dist/` with `scripts/third_party_licenses.py
 * web` (the Pages workflow) sets `VITE_THIRD_PARTY_LICENSES=1`; a plain
 * `pnpm build` does not, so it never links to a missing file.
 */
function licensesUrl(): string | undefined {
  return import.meta.env.VITE_THIRD_PARTY_LICENSES
    ? `${import.meta.env.BASE_URL}THIRD-PARTY-LICENSES.txt`
    : undefined;
}

export default function App() {
  const [boardViews] = useState(() => new Map<string, BoardView>());
  const [board, setBoard] = useState<Board>(initialBoard);
  useEffect(() => showBoardInUrl(board), [board]);
  const bootSession = useBootSettings(board);

  const incoming = useIncomingShare(board, useCallback((linkedBoard: Board) => {
    setBoard(linkedBoard);
  }, []));

  const { consume: consumeIncoming } = incoming;
  // The destination workbench owns a new worker after a board change.
  const pendingSnapshot = useRef<Uint8Array | undefined>(undefined);
  const takePendingSnapshot = useCallback(() => {
    const bytes = pendingSnapshot.current;
    pendingSnapshot.current = undefined;
    return bytes;
  }, []);
  const handleBoardChange = useCallback((newBoard: Board, snapshot?: Uint8Array) => {
    pendingSnapshot.current = snapshot;
    saveBoard(newBoard);
    setBoard(newBoard);
    consumeIncoming();
  }, [consumeIncoming]);

  return (
    <Workbench
      boardViews={boardViews}
      key={incoming.gate ? "pending" : board}
      pendingLink={incoming.gate}
      board={board}
      onBoardChange={handleBoardChange}
      takePendingSnapshot={takePendingSnapshot}
      incomingShare={incoming.stateToApply}
      incomingError={incoming.error ? `Could not open the shared link: ${incoming.error}` : undefined}
      onDismissIncomingError={incoming.dismissError}
      bootSession={bootSession}
    />
  );
}
