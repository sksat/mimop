import { ThemePicker } from "./components/ThemePicker";
import { EthernetPanel } from "./components/EthernetPanel";
import { DevicePins } from "./components/board/DevicePins";
import { devicePins } from "./devices/busDevices";
import { useState, useCallback, useEffect, useMemo, useRef } from "react";
import "./styles/workbench.css";
import type { Board } from "./wasm";
import {
  BOARD_UART_PORTS,
  getBoardInfo,
  initialBoard,
  saveBoard,
  showBoardInUrl,
} from "./boards";
import { ElfLoader } from "./components/ElfLoader";
import { Controls } from "./components/Controls";
import { UartTerminal } from "./components/UartTerminal";
import { RecordedInputs } from "./components/RecordedInputs";
import { analogLevels, drivenPins, initialRecording } from "./recording/log";
import type { BoardInputProps } from "./components/board/pinInput";
import { analogByPin } from "./components/board/adcInput";
import { ScenarioPanel } from "./components/scenario/ScenarioPanel";
import { useScenarioDraft } from "./hooks/useScenarioDraft";
import { StatusBar } from "./components/StatusBar";
import { DebugDrawer } from "./components/DebugDrawer";
import { BoardSelector } from "./components/board/Selector";
import { PicoBoard } from "./components/board/Pico";
import { Pico2Board } from "./components/board/Pico2";
import { XiaoBoard } from "./components/board/Xiao";
import { XiaoRp2350Board } from "./components/board/XiaoRp2350";
import { Nucleo144Board } from "./components/board/Nucleo144Board";
import { Nucleo64Board } from "./components/board/Nucleo64Board";
import { BluePillBoard } from "./components/board/BluePillBoard";
import { ArduinoUnoBoard } from "./components/board/ArduinoUno";
import { PinInputList } from "./components/board/PinInputList";
import { AnalogInputPanel } from "./components/board/AnalogInputPanel";
import { useEmulatorWorker } from "./hooks/useEmulatorWorker";
import { useSampleLoader } from "./hooks/useSampleLoader";
import { useShareLink } from "./hooks/useShareLink";
import { useIncomingShare } from "./hooks/useIncomingShare";
import { useApplySharedState } from "./hooks/useApplySharedState";
import { ShareButton } from "./components/ShareButton";
import { useSavedState } from "./hooks/useSavedState";
import { StateControls } from "./components/StateControls";
import { SharedLinkNotice } from "./components/SharedLinkNotice";
import type { SharedState } from "./share/link";
import type { GpioSnapshot, LedRgb } from "./worker/protocol";
import { BusDevices } from "./components/BusDevices";
import { BootMmioSettings } from "./components/BootMmioSettings";
import { useBootSettings, type BootSession } from "./hooks/useBootSettings";
import { useSharedBootGate } from "./hooks/useSharedBootGate";
import { RomFilePicker } from "./components/RomFilePicker";
import { boardSoc } from "./boot/bootConfig";

interface BoardArtProps {
  board: Board;
  ledOn: boolean | undefined;
  ledMask?: number;
  ledRgb: LedRgb | undefined;
  gpio: GpioSnapshot | undefined;
  input?: BoardInputProps;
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
function BoardArt({ board, ledOn, ledRgb, ledMask, gpio, input }: BoardArtProps) {
  switch (board) {
    case "pico":
      return <PicoBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "pico2":
      return <Pico2Board ledOn={ledOn} gpio={gpio} input={input} />;
    case "xiao-rp2040":
      return <XiaoBoard ledOn={ledOn} ledRgb={ledRgb} gpio={gpio} input={input} />;
    case "arduino-uno":
      return <ArduinoUnoBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "nucleo-h743zi2":
    case "nucleo-h753zi":
      return <Nucleo144Board id={board} ledMask={ledMask} gpio={gpio} input={input} />;
    case "blue-pill":
      return <BluePillBoard ledOn={ledOn} gpio={gpio} input={input} />;
    case "nucleo-f411re":
    case "nucleo-l476rg":
    case "nucleo-f446re":
    case "nucleo-g071rb":
      return <Nucleo64Board board={board} ledOn={ledOn} gpio={gpio} input={input} />;
    case "xiao-rp2350":
      // UI-10: the XIAO RP2350 runs firmware now, so it has a picker
      // entry and dedicated art instead of the old `null` placeholder.
      // Its single GP25 user LED goes through `ledOn`, not `ledRgb` —
      // only the RP2040 sibling has three discrete R/G/B dies.
      return <XiaoRp2350Board ledOn={ledOn} gpio={gpio} input={input} />;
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

/**
 * WF-D: output box height for the stacked terminals. A single-UART
 * board keeps the historical 200px; multiple UARTs plus a possible RTT pane
 * do not fit the column at that size, so each box gives up 50px.
 */
const UART_HEIGHT_SINGLE = 200;
const UART_HEIGHT_STACKED = 150;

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

function Workbench({
  board,
  onBoardChange,
  incomingShare,
  incomingError,
  onDismissIncomingError,
  bootSession,
}: {
  board: Board;
  onBoardChange: (board: Board) => void;
  incomingShare?: SharedState;
  incomingError?: string;
  onDismissIncomingError: () => void;
  bootSession: BootSession;
}) {
  const emu = useEmulatorWorker(board, bootSession);
  const { incomingToApply, romMissing: linkRomMissing, requiredRom, mismatch: linkRomMismatch, bootDirect, devicesRejected: linkDevicesRejected } = useSharedBootGate(incomingShare, emu, bootSession);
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
    disabledReason: emu.loaded && !emu.resetAvailable ? "Attach firmware before changing settings after a state restore" : undefined,
  };
  const recordingAnalog = emu.recording?.analog;
  const analog = useMemo(() => analogLevels({ analog: recordingAnalog ?? {} }), [recordingAnalog]);
  const appliedAnalogByPin = useMemo(() => analogByPin(board, emu.inputCaps, analog), [board, emu.inputCaps, analog]);
  const sendBoardInput = emu.sendBoardInput;
  const onButton = useCallback((name: string, pressed: boolean) => {
    sendBoardInput({ kind: "button", name, pressed });
  }, [sendBoardInput]);
  const boardInput: BoardInputProps = {
    enabled: emu.loaded && emu.wasmReady && !scenarioBusy,
    disabledReason: scenarioBusy ? "Pins are locked while a scenario runs" : !emu.wasmReady ? "Wait for the emulator to load" : !emu.loaded ? "Load firmware to drive pins" : undefined,
    driven: drivenPins(emu.recording ?? initialRecording()),
    analog,
    analogByPin: appliedAnalogByPin,
    pending: emu.pendingDrives,
    pendingAnalog: emu.pendingAnalog,
    caps: emu.inputCaps,
    onDrive: (pin, level) => emu.sendBoardInput({ kind: "gpio", pin, level }),
    onAnalog: (channel, millivolts) => emu.sendBoardInput({ kind: "adc", channel, millivolts }),
    onReset: () => emu.sendBoardInput({ kind: "reset" }),
    onButton,
  };
  const openRecordedScenario = useCallback((source: string) => {
    showShared(source);
    setScenarioOpenRequest((n) => n + 1);
  }, [showShared]);
  const [debugDrawerOpen, setDebugDrawerOpen] = useState(false);
  const firmwareInputRef = useRef<HTMLInputElement>(null);
  const runRef = useRef<HTMLButtonElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const shareRef = useRef<HTMLButtonElement>(null);
  const focusAfterEmptyLoad = useRef(false);
  const emptyFileChooser = useRef(false);
  const sampleLoader = useSampleLoader(board, emu);
  const savedState = useSavedState(board, emu.saveState, emu.restoreState, emu.bootConfig.bootRom?.sha256, !emu.loadInProgress && !emu.running, emu.setBootRomForRestore);
  const shareLink = useShareLink({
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
    saveState: emu.saveState,
    liveBoot: emu.liveBoot,
    bootConfig: emu.bootConfig,
  });
  const shared = useApplySharedState(incomingToApply, emu, sampleLoader, showShared);
  useEffect(() => {
    if (!focusAfterEmptyLoad.current) return;
    if (emu.uiState === "ready") {
      focusAfterEmptyLoad.current = false;
      runRef.current?.focus();
    } else if (emu.uiState === "load-failed") {
      focusAfterEmptyLoad.current = false;
      retryRef.current?.focus();
    }
  }, [emu.uiState]);

  const uartPorts = BOARD_UART_PORTS[board];
  const uartHeight =
    uartPorts.length > 1 ? UART_HEIGHT_STACKED : UART_HEIGHT_SINGLE;

  const { pushUartRx } = emu;
  /**
   * WF-D: one RX sender per port, built once per board.
   *
   * `port` is a fresh binding on each `for…of` iteration, so every
   * closure captures its own value — the classic single-`let` loop
   * variable would leave all of them writing to the last port. Building
   * them here rather than inline in the JSX also keeps each callback
   * referentially stable, without which the memoised `UartTerminal`
   * would re-render on every parent update anyway.
   */
  const sendToPort = useMemo(() => {
    const senders = new Map<number, (data: Uint8Array) => void>();
    for (const port of uartPorts) {
      senders.set(port, (data: Uint8Array) => pushUartRx(port, data));
    }
    return senders;
  }, [uartPorts, pushUartRx]);

  if (!emu.wasmReady) {
    return <div className="loading-screen">Initializing emulator</div>;
  }

  return (
    <>
      <DebugDrawer
        open={debugDrawerOpen}
        onClose={() => setDebugDrawerOpen(false)}
        debugSnapshotRaw={emu.debugSnapshotRaw}
        subscribeDebugSnapshot={emu.subscribeDebugSnapshot}
        unsubscribeDebugSnapshot={emu.unsubscribeDebugSnapshot}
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
              samples={sampleLoader.samples}
              onLoadSample={async (sample) => {
                emptyFileChooser.current = false;
                await sampleLoader.loadSelectedSample(sample);
              }}
              onOpenFile={() => {
                emptyFileChooser.current = false;
              }}
              onFileChosen={() => {
                if (emptyFileChooser.current) {
                  focusAfterEmptyLoad.current = true;
                }
                emptyFileChooser.current = false;
              }}
              state={emu.uiState}
              fileName={emu.fileName}
              loadError={emu.loadError}
              loadErrorKind={emu.loadErrorKind}
              disabled={emu.running || scenarioBusy || loadBusy || !!linkRomMissing}
              loadInProgress={loadBusy}
              onBeginRead={emu.beginFileRead}
              onReadingChange={setReadingFile}
              onLoad={sampleLoader.loadFile}
              onReadError={emu.failFileRead}
              onRetry={sampleLoader.retry}
            />
          </div>
          <StateControls loaded={emu.loaded} wasmReady={emu.wasmReady} running={emu.running} scenarioRunning={scenarioBusy} loadInProgress={loadBusy} state={savedState} />
          <div className="boot-status">
            <StatusBar state={emu.uiState} haltReason={emu.haltReason} />
            {emu.liveBoot.mode === "rom-flash" && <span className="boot-badge">ROM boot ({emu.liveBoot.stepping})</span>}
            {emu.liveBoot.mmio === "lenient" && <span className="boot-badge">lenient MMIO</span>}
          </div>
        </div>
        <div className="toolbar-run">
          <Controls
            runRef={runRef}
            showHint={false}
            running={emu.running}
            scenarioRunning={scenarioBusy}
            loaded={emu.loaded && !linkRomMissing}
            halted={emu.halted}
            haltReason={emu.haltReason}
            tick={emu.tick}
            sysClkHz={emu.sysClkHz}
            speed={emu.speed}
            targetSpeed={emu.targetSpeed}
            onRun={emu.run}
            onPause={emu.pause}
            onStep={emu.step}
            onReset={emu.reset}
            resetAvailable={emu.resetAvailable}
            loadInProgress={loadBusy}
            onSetTargetSpeed={emu.setTargetSpeed}
            debugDrawerOpen={debugDrawerOpen}
            onToggleDebugDrawer={() => setDebugDrawerOpen((v) => !v)}
          />
          <ShareButton {...shareLink} downloadState={savedState.save} buttonRef={shareRef} />
        </div>
        {(!emu.loaded || emu.halted || emu.running || loadBusy) && (
          <p
            id={
              !emu.loaded || emu.halted || loadBusy
                ? "run-step-hint"
                : undefined
            }
            className="toolbar-hint"
          >
            {toolbarHint(emu.running, loadBusy, emu.halted, emu.haltReason)}
          </p>
        )}
      </div>

      <div className="workbench-main" data-drawer-open={debugDrawerOpen}>
        <div className="workbench-controls">
          {incomingError && (
            <SharedLinkNotice
              kind="error"
              message={incomingError}
              onDismiss={onDismissIncomingError}
              returnFocusTo={shareRef}
            />
          )}
          {shared.notice && (
            <SharedLinkNotice {...shared.notice} onDismiss={shared.dismiss} returnFocusTo={shareRef} />
          )}
          {shared.needsRom && <div className="notice notice-info shared-rom-notice">Required boot ROM for shared state <RomFilePicker label="Select boot ROM" inputLabel="Shared state boot ROM file" expectedSize={boardSoc(board) === "rp2040" ? 16384 : 32768} onError={setRomFileError} onRom={(bytes) => { setRomFileError(null); emu.setBootRomForRestore(bytes); }} /></div>}
          {linkDevicesRejected && <div className="notice notice-info" role="status">The link&apos;s SPI / I2C devices were not attached: {linkDevicesRejected}</div>}
          {linkRomMissing && <div className="notice notice-info shared-rom-notice" role="status">This link requires boot ROM {requiredRom?.slice(0, 12)}. Select that ROM to load the firmware. <RomFilePicker label="Select boot ROM" inputLabel="Link boot ROM file" expectedSize={boardSoc(board) === "rp2040" ? 16384 : 32768} disabled={emu.bootSettingBusy || loadBusy} onError={setRomFileError} onRom={(bytes) => { setRomFileError(null); emu.setBootRom(bytes); }} /> {linkRomMismatch && <span>Selected ROM {linkRomMismatch.slice(0, 12)} does not match the link&apos;s {requiredRom?.slice(0, 12)}.</span>} <button type="button" disabled={emu.bootSettingBusy || loadBusy} onClick={bootDirect}>Boot direct instead</button></div>}
          {romFileError && <p role="alert">{romFileError}</p>}
          {emu.sampleError && (
            <div className="notice notice-error" role="alert">
              <span>{emu.sampleError}</span>
              <button
                type="button"
                onClick={() => {
                  if (!loadBusy) sampleLoader.retry();
                }}
                aria-disabled={loadBusy}
              >
                Try again
              </button>
              <button
                type="button"
                aria-label="Dismiss sample error"
                onClick={emu.dismissSampleError}
              >
                Dismiss
              </button>
            </div>
          )}
          {(emu.uiState === "no-firmware" || emu.uiState === "load-failed") && (
            <section className="firmware-empty" aria-label="Load firmware to start">
              <h2>Load firmware to start</h2>
              <p>
                Choose an ELF file built for {getBoardInfo(board).displayName},
                or drop it anywhere on this page.
              </p>
              <button
                type="button"
                className="btn elf-choose-primary"
                disabled={emu.running || loadBusy || !!linkRomMissing}
                onClick={() => {
                  emptyFileChooser.current = true;
                  firmwareInputRef.current?.click();
                }}
              >
                Choose ELF file
              </button>
              {sampleLoader.samples.length > 0 && (
                <div className="elf-samples" role="group" aria-label="Try a sample">
                  <p>Try a sample</p>
                  {sampleLoader.samples.map((sample) => (
                    <button
                      key={sample.id}
                      type="button"
                      className="elf-sample-row"
                      aria-label={`${sample.title}: ${sample.description}`}
                      disabled={emu.running || loadBusy || !!linkRomMissing}
                      onClick={() => {
                        emptyFileChooser.current = false;
                        focusAfterEmptyLoad.current = true;
                        void sampleLoader.loadSelectedSample(sample);
                      }}
                    >
                      <span className="elf-sample-title">{sample.title}</span>
                      <span className="elf-sample-description">{sample.description}</span>
                    </button>
                  ))}
                </div>
              )}
              {sampleLoader.samplesError && (
                <p className="samples-note">
                  Samples could not be loaded.{" "}
                  <button
                    type="button"
                    className="btn"
                    onClick={sampleLoader.retrySamples}
                  >
                    Retry
                  </button>
                </p>
              )}
            </section>
          )}
          <BootMmioSettings board={board} config={emu.bootConfig} live={emu.liveBoot} storedRom={bootSession.rom?.info} {...settingsControls} warnings={emu.mmioWarnings} notice={emu.bootNotice} onMmio={emu.setMmioPolicy} onRom={emu.setBootRom} onDirect={emu.clearBootRom} />
          <BusDevices board={board} {...settingsControls} {...emu.busDevices} specs={emu.bootConfig.devices} onChange={emu.setBusDevices} />
          {emu.inputCaps?.ethernet && <EthernetPanel board={board} capture={emu.capture} onClear={emu.clearCapture}
            plugged={emu.recording.ethernet} pending={emu.pendingEthernet}
            disabledReason={scenarioBusy ? "Cable locked while a scenario runs" : !boardInput.enabled ? "Load firmware to change the cable" : undefined}
            onCable={plugged => emu.sendBoardInput({ kind: "ethernet", plugged })} />}
          <div className="workbench-sidebar">
            <DevicePins.Provider value={devicePins(emu.bootConfig.devices, emu.busDevices.devices, board)}>
              <BoardArt board={board} ledOn={emu.ledOn} ledRgb={emu.ledRgb} ledMask={emu.ledMask} gpio={emu.gpio} input={emu.inputCaps ? boardInput : undefined} />
            </DevicePins.Provider>
            <PinInputList board={board} input={emu.inputCaps ? boardInput : undefined} />
            <AnalogInputPanel board={board} input={emu.inputCaps ? boardInput : undefined} />
          </div>
          <div className="uart-container">
            <h2 className="output-heading">Output</h2>
            {/*
              WF-D: mount every UART pane in one stack so simultaneous
              output remains visible. Empty ports collapse to a row and
              unread badges identify output hidden by the user. Tabs or
              auto-switching would make a printing port easy to miss.
              `uartHeight` limits the cost of showing multiple output boxes.

              UI-7: every UART pane gets the RX input (the device sees
              keystrokes as incoming bytes via `push_uart_rx`). RTT /
              defmt terminals are host-side observation only — the
              device has no symmetric receive path, so they deliberately
              get no `onSend`.
            */}
            {uartPorts.map((port) => (
              <UartTerminal
                key={port}
                label={`UART${port} Output`}
                output={emu.terminals.uart[port]}
                height={uartHeight}
                onSend={sendToPort.get(port)}
                inputDisabled={scenarioBusy}
              />
            ))}
            <UartTerminal output={emu.terminals.rtt} height={uartHeight} label="RTT Output" hideEmpty />
            <UartTerminal output={emu.terminals.defmt} height={uartHeight} label="defmt Output" hideEmpty />
            {emu.rttAvailable === false && (
              <p className="rtt-capability">
                RTT: not used by this firmware (no _SEGGER_RTT symbol)
              </p>
            )}
            <RecordedInputs
              board={board}
              recording={emu.recording ?? initialRecording()}
              sysClkHz={emu.sysClkHz}
              endTick={emu.tick}
              buttons={emu.inputCaps?.buttons ?? []}
              enabled={boardInput.enabled}
              running={emu.running}
              onButton={onButton}
              onOpenScenario={emu.scenario ? openRecordedScenario : undefined}
              liveBoot={emu.liveBoot}
            />
            {emu.scenario && <ScenarioPanel
              board={board}
              source={scenarioSource}
              onSourceChange={setScenarioSource}
              openShared={incomingShare?.scn !== undefined}
              openRequest={scenarioOpenRequest}
              samples={sampleLoader.samples}
              loadedSampleId={sampleLoader.source?.kind === "sample" ? sampleLoader.source.sample.id : undefined}
              loadSample={sampleLoader.loadSelectedSample}
              loaded={emu.loaded && emu.resetAvailable}
              running={emu.running}
              sysClkHz={emu.sysClkHz}
              tick={emu.tick}
              scenario={emu.scenario}
              runScenario={(source, options) => { markTouched(); emu.runScenario(source, options); }}
              stopScenario={emu.stopScenario}
              compileScenario={emu.compileScenario}
              requestScenarioTypes={emu.requestScenarioTypes}
            />}
            {emu.error && (
              <div className="notice notice-error" role="alert">
                <span>{emu.error}</span>
                <button
                  type="button"
                  aria-label="Dismiss error"
                  onClick={emu.dismissError}
                >
                  Dismiss
                </button>
              </div>
            )}
            {emu.warning && (
              <div className="notice notice-info" role="status">
                <span>{emu.warning}</span>
                <button
                  type="button"
                  aria-label="Dismiss notice"
                  onClick={emu.dismissWarning}
                >
                  Dismiss
                </button>
              </div>
            )}
          </div>
        </div>
      </div>
    </>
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
  const [board, setBoard] = useState<Board>(initialBoard);
  useEffect(() => showBoardInUrl(board), [board]);
  const bootSession = useBootSettings(board);
  const licenses = licensesUrl();
  const incoming = useIncomingShare(board, useCallback((linkedBoard: Board) => {
    setBoard(linkedBoard);
  }, []));

  const { consume: consumeIncoming } = incoming;
  const handleBoardChange = useCallback((newBoard: Board) => {
    saveBoard(newBoard);
    setBoard(newBoard);
    consumeIncoming();
  }, [consumeIncoming]);

  return (
    <div className="workbench">
      <div className="workbench-header">
        <h1 className="workbench-title">
          <span aria-hidden="true">&gt;</span> mimop
        </h1>
        <div className="workbench-header-right">
          <ThemePicker />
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
        </div>
      </div>

      {incoming.gate ? (
        <div className="loading-screen">Initializing emulator</div>
      ) : (
        <Workbench
          key={board}
          board={board}
          onBoardChange={handleBoardChange}
          incomingShare={incoming.stateToApply}
          incomingError={incoming.error ? `Could not open the shared link: ${incoming.error}` : undefined}
          onDismissIncomingError={incoming.dismissError}
          bootSession={bootSession}
        />
      )}
    </div>
  );
}
