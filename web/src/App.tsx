import { ProjectPicker, Unsaved } from "./workbench/ProjectPicker";
import { useProject, type Replace } from "./hooks/useProject";
import type { OpenedProject } from "./projectState";
import { isShareFragment } from "./share/link";
import { nativeToken } from "./session/websocket";
import {ConnectedComponents} from "./connected/ConnectedComponents";
import type { View as BoardView } from "./workbench/boardView";
import { BoardViewport } from "./workbench/BoardViewport";
import { Icon } from "./components/Icon";
import { SpeedPicker } from "./components/Controls";
import { ThemePicker } from "./components/ThemePicker";
import { Timeline } from "./workbench/Timeline";
import { Dock, type View } from "./workbench/Dock";
import { Welcome } from "./workbench/Welcome";
import { DOCS_URL, SOURCE_URL } from "./links";
import { RecordedInputs } from "./components/RecordedInputs";
import { ScenarioPanel } from "./components/scenario/ScenarioPanel";
import { Components } from "./components/Components";
import { BootMmioSettings } from "./components/BootMmioSettings";

import { useSyncExternalStore, useState, useCallback, useEffect, useMemo, useRef, useEffectEvent } from "react";
import "./styles/workbench.css";
import "./styles/layout.css";
import type { Board } from "./wasm";
import {
  initialBoard,
  saveBoard,
  showBoardInUrl,
} from "./boards";
import { analogLevels, drivenPins, initialRecording } from "./recording/log";
import type { BoardInputProps } from "./components/board/adapter";
import { analogByPin, analogPins } from "./components/board/adcInput";
import { useScenarioDraft } from "./hooks/useScenarioDraft";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";
import { useSampleLoader } from "./hooks/useSampleLoader";
import { isOwnAddress, useProjectAddress } from "./hooks/useProjectAddress";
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
import { BootDriveNotice, Notices, RuntimeNotices } from "./workbench/Notices";
import { useNewVersion } from "./newVersion";

const phone = window.matchMedia?.("(max-width: 899px)");
function watchPhone(notify: () => void) {
  phone?.addEventListener("change", notify);
  return () => phone?.removeEventListener("change", notify);
}

function Workbench({
  boardViews,
  board: requestedBoard,
  replace, opened, linked, fresh, home, emu, takePendingSnapshot,
  incomingShare,
  incomingError, ownAddress,
  onDismissIncomingError,
  bootSession, pendingLink,
}: {
  board: Board;
  replace: Replace;
  opened?: OpenedProject;
  linked: string|null;
  fresh: boolean;
  home: boolean;
  emu: ReturnType<typeof useEmulatorWorker>;
  takePendingSnapshot: () => Uint8Array | undefined;
  boardViews: Map<string, BoardView>;
  incomingShare?: SharedState;
  incomingError?: string;
  ownAddress: boolean;
  onDismissIncomingError: () => void;
  bootSession: BootSession;
  pendingLink: boolean;
}) {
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
  } = useScenarioDraft(board, emu.scenario?.status, fresh || (incomingShare && !ownAddress) ? opened?.draft ?? "" : undefined);
  const [projectSeed,setProjectSeed] = useState(opened?.project.seed ?? incomingShare?.seed ?? "0");
  const sampleLoader = useSampleLoader(board, {...emu, components: emu.bootConfig.components}, showShared, incomingShare?.layout, opened);
  const { arrangement, projects } = sampleLoader;
  const shared = useApplySharedState(incomingToApply, emu, sampleLoader, showShared, ownAddress);
  const project = useProject({
    board, opened, loader: sampleLoader, components: emu.bootConfig.components,
    fixedSysClock: emu.bootConfig.fixedSysClock, draft: scenarioSource, seed: projectSeed, replace, linked,
    ready: !initializing && !denied.firmware, loaded: emu.loaded,
    sharedReady: shared.ready && emu.bootConfigReady, sharedTitle: incomingShare?.title,
  });
  const loadBusy = emu.loadInProgress || readingFile || project.busy;
  const settingsControls = {
    running: emu.running,
    busy: loadBusy || scenarioBusy || !emu.bootConfigReady || emu.bootSettingBusy,
    disabledReason: emu.loaded && !emu.resetAvailable ? "Attach firmware before changing settings after a snapshot restore" : undefined,
  };
  const componentsLocked = denied.wiring ?? settingsControls.disabledReason ?? (settingsControls.running ? "Pause before changing components" :
    settingsControls.busy ? "Wait for loading to finish" : undefined);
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
    usbCable: emu.usb?.cable,
    onUsbCable: plugged => emu.sendUsb({ type: "usb_cable", plugged }),
    onDrive: (pin, level) => emu.sendBoardInput({ kind: "gpio", pin, level }),
    onAnalog: (channel, millivolts) => emu.sendBoardInput({ kind: "adc", channel, millivolts }),
    onReset: () => emu.sendBoardInput({ kind: "reset" }),
    onButton,
    heldPins: emu.heldPins,
    onBootsel: emu.loaded && emu.inputCaps?.buttons.includes("bootsel") ? () => {
      onButton("bootsel", true);
      sendBoardInput({ kind: "reset" });
      onButton("bootsel", false);
    } : undefined,
  };
  const [view, setView] = useState<View>(incomingShare?.scn !== undefined && !ownAddress ? "Scenario" : "Board");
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
  const [views] = useState(() => opened ? new Map<string, BoardView>() : boardViews);
  const [welcome, setWelcome] = useState(() =>
    home || (!nativeToken && board === "pico" && !location.search && !location.hash && !incomingShare && !incomingError));
  const showWelcome = !denied.firmware && welcome && emu.uiState === "no-firmware";
  const startAfterLoad = useRef(!!opened?.run);
  const focusAfterEmptyLoad = useRef(!!opened?.run);
  const emptyFileChooser = useRef(false);
  const savedState = useSavedState(board, emu.saveState, emu.restoreState, emu.bootConfig.bootRom?.sha256, !denied.saveState && !loadBusy && !emu.running && !scenarioBusy, project.create);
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
    title: project.title,
    seed: projectSeed,
  });
  const [restoredLoad, setRestoredLoad] = useState<number>();
  if (incomingShare?.state && shared.ready && restoredLoad === undefined) setRestoredLoad(emu.loadId);
  // Until other firmware is loaded, the link of a snapshot says more than the project can.
  const showsSnapshot = !!incomingShare?.state && (restoredLoad ?? emu.loadId) === emu.loadId;
  useProjectAddress({
    hold: initializing || loadBusy || !emu.bootConfigReady || !shared.settled || showsSnapshot ||
      (linked !== null && !emu.loaded) || showWelcome,
    unchanged: project.unchanged,
    board, title: project.title, source: sampleLoader.source, loaded: emu.loaded, fileName: emu.fileName,
    arrangement, targetSpeed: emu.targetSpeed, scenario: scenarioTouched ? scenarioSource : undefined, seed: projectSeed,
    analog: boardInput.analog, liveBoot: emu.liveBoot, bootConfig: emu.bootConfig, missing: incomingShare?.missing,
  });
  const run = emu.run;
  useEffect(() => {
    if (startAfterLoad.current) {
      if (emu.uiState === "ready") {
        startAfterLoad.current = false;
        run();
        return;
      }
      if (emu.uiState === "load-failed" || emu.sampleError) startAfterLoad.current = false;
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
    setBootRom, clearBootRom, busComponents, setComponents, capture, clearCapture,
    pendingEthernet, recording, sysClkHz, tick, scenario,
    loaded, resetAvailable, runScenario, compileScenario, requestScenarioTypes } = emu;
  const changeComponents = (specs: string[], replaced?: { from: string; to: string }) => {
    if (replaced) arrangement.rename(replaced.from, replaced.to, bootConfig.components);
    setComponents(specs);
  };
  const refused = busComponents.error;
  useEffect(() => {
    if (refused) arrangement.keep(bootConfig.components);
  }, [refused, arrangement, bootConfig.components]);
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
    project.dismiss();
    emptyFileChooser.current = false;
    focusAfterEmptyLoad.current = !loaded;
    setWelcome(false);
    document.getElementById("firmware-menu")?.hidePopover?.();
  };

  const updated = useNewVersion(project.failure?.message ?? emu.sampleError ?? emu.error ?? emu.loadError ?? (samplesError ? "samples" : undefined));
  return (
    <div className="workbench" inert={project.busy || (initializing && !showWelcome)}>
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
          onBoardChange={project.create}
          onHome={nativeToken || loadBusy || scenarioBusy ? undefined : project.home}
          project={<ProjectPicker title={project.title} dirty={project.dirty} projects={projects} current={opened?.sample?.id ?? currentSample}
            denied={denied.firmware} disabled={!!denied.firmware || initializing || scenarioBusy || loadBusy || !!linkRomMissing}
            choose={project.choose} create={()=>project.create(board)} open={project.open} save={project.save}/>}
          openProject={file=>{emu.finishFileRead();project.open(file);}}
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
          loadFile={(data,name)=>{project.dismiss();sampleLoader.loadFile(data,name);}}
          bootDrive={emu.bootDrive}
          copyFile={async (data, name) => {
            if (await emu.copyUf2(data, name)) sampleLoader.rememberAttachedFile(name, data);
          }}
          retry={sampleLoader.retry}
          currentSample={sampleLoader.pendingSampleId ?? currentSample}
          retrySamples={samplesError ? retrySamples : undefined}
          onChooseSample={onChooseSample}
        />
        {project.finish && <Unsaved save={project.save} finish={project.finish}/>}
        {savedState.error && <SnapshotError state={savedState} selectRom={emu.setBootRomForRestore} />}
        <dialog id="settings" aria-label="Settings">
          <form method="dialog"><button aria-label="Close settings"><Icon name="close" /></button></form>
          <h2>Settings</h2>
          {isPhone && <ThemePicker />}
          <SpeedPicker speed={emu.speed} speedReason={denied.speed} targetSpeed={emu.targetSpeed} onSetTargetSpeed={emu.setTargetSpeed} />
          <BootMmioSettings
            board={board} config={bootConfig} live={liveBoot} storedRom={storedRom}
            {...settingsControls} disabledReason={denied.boot ?? settingsControls.disabledReason} warnings={mmioWarnings} notice={bootNotice}
            onMmio={setMmioPolicy} onRom={setBootRom} onDirect={clearBootRom}
          />
          <nav className="workbench-links" aria-label="Project links">
            <a href={DOCS_URL} target="_blank" rel="noreferrer">
              Documentation
            </a>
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
              updated={updated}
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
              sampleError={project.failure?.message ?? emu.sampleError}
              dismissSampleError={project.failure ? project.dismiss : emu.dismissSampleError}
              retry={project.failure?.retry ?? sampleLoader.retry}
            />
            {nativeToken && emu.connection.state === "open" && (emu.role === "observe" ? <button onClick={emu.takeControl}>Take control</button> : <span>Native run · Control</span>)}
            {emu.bootDrive && <BootDriveNotice drive={emu.bootDrive} chooseFile={denied.firmware ? undefined : () => {
              emptyFileChooser.current = false;
              firmwareInputRef.current?.click();
            }} />}
            <RuntimeNotices
              error={emu.error}
              dismissError={emu.dismissError}
              warning={emu.warning}
              dismissWarning={emu.dismissWarning}
            />
          </div>
          <button disabled={!!denied.wiring || !busComponents.supported} aria-description={denied.wiring} className="connect" popoverTarget="connections"><Icon name="connect" /> <span>Add component</span></button>
          <div id="connections" className="popup" popover="auto">
            <Components board={board} caps={emu.inputCaps} {...settingsControls} disabledReason={denied.wiring ?? settingsControls.disabledReason} {...busComponents} specs={bootConfig.components} onChange={setComponents} />
          </div>
          {showWelcome && <Welcome consoleProject={projects.find(item=>item.id==="dma-cpu-gamepico")} initializing={initializing} failed={samplesError} samples={samples} busy={loadBusy}
            start={sample => {
              if (projects.includes(sample)) return project.choose(sample,true);
              onChooseSample();
              startAfterLoad.current = true;
              void loadSelectedSample(sample);
            }}
            chooseFile={onChooseFile}
            chooseBoard={() => {
              setWelcome(false);
              requestAnimationFrame(() => document.getElementById("board-select")?.click());
            }}
          />}
          <BoardViewport views={views} arrangement={arrangement} board={board} inactive={showWelcome}>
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
              componentStatus={emu.busComponents.componentStatus}
              ledOn={emu.ledOn}
              ledRgb={emu.ledRgb}
              ledMask={emu.ledMask}
              gpio={emu.gpio}
            />
            <ConnectedComponents gpio={emu.gpio} board={board} componentStatus={emu.busComponents.componentStatus} config={emu.bootConfig} canvas={emu.canvas} input={boardInput} running={emu.running}
              editing={busComponents.supported ? { project: arrangement, caps: emu.inputCaps, disabledReason: componentsLocked, error: busComponents.error, onChange: changeComponents } : undefined}
              layout={{at:arrangement.at, id:opened?.sample?.id ?? incomingShare?.sample}}/>
          </BoardViewport>
        </section>
        <div style={{ display: "contents" }} inert={initializing}>
          <Dock board={board} view={view} select={setView} emu={emu} terminal={
            <TerminalPanel inputReason={denied.input} key={emu.loadId}
              board={board}
              scenarioBusy={scenarioBusy}
              usb={emu.inputCaps?.usb ? emu.usb ?? { cable:false, status:"detached" } : undefined}
              sendUsb={emu.sendUsb}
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

interface Session {
  key: number;
  board: Board;
  opened?: OpenedProject;
  home?: boolean;
  settings?: Pick<BootSession, "mmio" | "rom" | "speed">;
}

type Pending = Session & {snapshot?: Uint8Array; resolve: () => void; reject: (error: Error) => void};

// Prepare the destination in its own worker. Only the committed worker mounts a UI.
function BoardSession({session, pending, settle, children, defer}: {
  session: Session;
  pending?: Pending;
  settle: (next: Pending, error?: Error) => void;
  children: (emu: ReturnType<typeof useEmulatorWorker>, boot: BootSession) => React.ReactNode;
  defer: boolean;
}) {
  const boot = useBootSettings(session.board, session.settings);
  const emu = useEmulatorWorker(session.board, boot, defer);
  const started = useRef(false);
  const { wasmReady, bootConfigReady, error, loadProject, loaded, loadError } = emu;
  useEffect(() => {
    if (!pending) return;
    const reason = error || loadError;
    if (reason) return settle(pending, Error(reason));
    if (!wasmReady || !bootConfigReady) return;
    if (!pending.opened || loaded) return settle(pending);
    if (started.current) return;
    started.current = true;
    const {bytes, project} = pending.opened;
    void loadProject(bytes, project.file, project.components ?? [], project.peer, project.fixedSysClock).catch(e => settle(pending, e));
  }, [pending, settle, wasmReady, bootConfigReady, error, loadProject, loaded, loadError]);
  return pending ? null : children(emu, boot);
}

/** A native run has one emulator and one connection, which stay while the board and the project change. */
function NativeSession({active, pending, settle, follow, children}: {
  active: Session;
  pending?: Pending;
  settle: (next: Pending, error?: Error) => void;
  follow: (board: Board, remount: boolean) => void;
  children: (emu: ReturnType<typeof useEmulatorWorker>, boot: BootSession) => React.ReactNode;
}) {
  const [first] = useState(active.board);
  const boot = useBootSettings(first);
  const emu = useEmulatorWorker(first, boot, false);
  const [ready, setReady] = useState<Pending>();
  const asked = useRef<Pending>(undefined);
  const loading = useRef<Pending>(undefined);
  const { board, requestBoard, loadProject, loaded, loadError } = emu;
  const fail = useEffectEvent((next: Pending, error: Error) => {
    // The message belongs to the workbench that asked, so keep it.
    if (board) follow(board, false);
    settle(next, error);
  });
  useEffect(() => {
    if (!pending || asked.current === pending) return;
    asked.current = pending;
    void requestBoard(pending.board).then(() => setReady(pending), e => fail(pending, e));
  }, [pending, requestBoard]);
  useEffect(() => {
    if (!pending || ready !== pending) return;
    if (!pending.opened || loaded) return settle(pending);
    if (loadError) return fail(pending, Error(loadError));
    if (loading.current === pending) return;
    loading.current = pending;
    const {bytes, project} = pending.opened;
    void loadProject(bytes, project.file, project.components ?? [], project.peer, project.fixedSysClock).catch(e => fail(pending, e));
  }, [pending, ready, loaded, loadError, loadProject, settle]);
  useEffect(() => {
    if (!pending && board && board !== active.board) follow(board, true);
  }, [pending, board, active.board, follow]);
  return children(emu, boot);
}

export default function App() {
  const [boardViews] = useState(() => new Map<string, BoardView>());
  const [active, setActive] = useState<Session>(() => ({key: 0, board: initialBoard()}));
  const [pending, setPending] = useState<Pending>();
  const [linked] = useState(() => isShareFragment(location.hash) ? null : new URLSearchParams(location.search).get("project"));
  const incoming = useIncomingShare(active.board, useCallback((board: Board) => {
    setActive({key: 0, board});
  }, []));
  const [ownAddress] = useState(isOwnAddress);
  const { consume, dismissError } = incoming;
  const pendingSnapshot = useRef<Uint8Array | undefined>(undefined);
  const takePendingSnapshot = useCallback(() => {
    const bytes = pendingSnapshot.current;
    pendingSnapshot.current = undefined;
    return bytes;
  }, []);
  useEffect(() => {
    if (active.key || linked === null) showBoardInUrl(active.board, active.opened?.sample?.id);
  }, [active, linked]);

  const settle = useCallback((next: Pending, error?: Error) => {
    setPending(undefined);
    if (error) {
      next.reject(error);
      return;
    }
    const {board, key, opened, home} = next;
    pendingSnapshot.current = next.snapshot;
    saveBoard(board);
    consume();
    dismissError();
    setActive({board, key, opened, home});
    next.resolve();
  }, [consume, dismissError]);

  const follow = useCallback((board: Board, remount: boolean) =>
    setActive(now => remount ? {board, key: now.key + 1} : {...now, board}), []);

  const workbench = (emu: ReturnType<typeof useEmulatorWorker>, bootSession: BootSession) => <Workbench
        key={active.key}
        boardViews={boardViews}
        emu={emu}
        linked={active.key ? null : linked}
        fresh={active.key !== 0}
        opened={active.opened}
        home={!!active.home}
        pendingLink={incoming.gate}
        board={active.board}
        replace={(board, opened, snapshot, home) => new Promise<void>((resolve, reject) => {
          const {speed, mmio, rom} = bootSession;
          setPending({board, snapshot, key: active.key + 1, opened, home, settings: {speed, mmio, rom}, resolve, reject});
        })}
        takePendingSnapshot={takePendingSnapshot}
        incomingShare={incoming.stateToApply}
        incomingError={incoming.error ? `Could not open the shared link: ${incoming.error}` : undefined}
        onDismissIncomingError={dismissError}
        ownAddress={ownAddress}
        bootSession={bootSession}
      />;
  if (nativeToken) return <NativeSession active={active} pending={pending} settle={settle} follow={follow}>{workbench}</NativeSession>;
  return [active, ...(pending ? [pending] : [])].map(session =>
    <BoardSession key={incoming.gate ? "pending" : session.key} session={session}
      pending={session === pending ? pending : undefined} settle={settle} defer={incoming.gate}>
      {workbench}
    </BoardSession>);
}
