import { getBoardInfo } from "../boards";
import { initialRecording } from "../recording/log";
import type { BootSession } from "../hooks/useBootSettings";
import { EthernetPanel } from "../components/EthernetPanel";
import type { Board } from "../wasm";
import { RecordedInputs } from "../components/RecordedInputs";
import { ScenarioPanel } from "../components/scenario/ScenarioPanel";
import { BusDevices } from "../components/BusDevices";
import { BootMmioSettings } from "../components/BootMmioSettings";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import type { useSampleLoader } from "../hooks/useSampleLoader";

type ToolPanelProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "uiState" | "running" | "bootConfig" | "liveBoot" |
  "mmioWarnings" | "bootNotice" | "setMmioPolicy" | "setBootRom" |
  "clearBootRom" | "busDevices" | "setBusDevices" | "capture" |
  "clearCapture" | "pendingEthernet" | "sendBoardInput"
> & Pick<ReturnType<typeof useSampleLoader>,
  "samples" | "loadSelectedSample" | "samplesError" | "retrySamples"
> & {
  board: Board;
  loadBusy: boolean;
  linkRomMissing: boolean;
  onChooseFile: () => void;
  onChooseSample: () => void;
  scenarioBusy: boolean;
  inputEnabled: boolean;
  storedRom: NonNullable<BootSession["rom"]>["info"] | undefined;
  ethernet: boolean | undefined;
  plugged: boolean;
  settingsControls: { running: boolean; busy: boolean; disabledReason?: string };
};

export function ToolPanel({
  board, loadBusy, linkRomMissing, onChooseFile,
  onChooseSample, scenarioBusy, inputEnabled,
  storedRom, ethernet, plugged, settingsControls,
  uiState, running, bootConfig, liveBoot,
  mmioWarnings, bootNotice, setMmioPolicy, setBootRom,
  clearBootRom, busDevices, setBusDevices, capture,
  clearCapture, pendingEthernet, sendBoardInput, samples,
  loadSelectedSample, samplesError, retrySamples,
}: ToolPanelProps) {
  return (
    <>
      {(uiState === "no-firmware" || uiState === "load-failed") && (
        <section className="firmware-empty" aria-label="Load firmware to start">
          <h2>Load firmware to start</h2>
          <p>
            Choose an ELF file built for {getBoardInfo(board).displayName},
            or drop it anywhere on this page.
          </p>
          <button
            type="button"
            className="btn elf-choose-primary"
            disabled={running || loadBusy || !!linkRomMissing}
            onClick={onChooseFile}
          >
            Choose ELF file
          </button>
          {samples.length > 0 && (
            <div className="elf-samples" role="group" aria-label="Try a sample">
              <p>Try a sample</p>
              {samples.map((sample) => (
                <button
                  key={sample.id}
                  type="button"
                  className="elf-sample-row"
                  aria-label={`${sample.title}: ${sample.description}`}
                  disabled={running || loadBusy || !!linkRomMissing}
                  onClick={() => {
                    onChooseSample();
                    void loadSelectedSample(sample);
                  }}
                >
                  <span className="elf-sample-title">{sample.title}</span>
                  <span className="elf-sample-description">{sample.description}</span>
                </button>
              ))}
            </div>
          )}
          {samplesError && (
            <p className="samples-note">
              Samples could not be loaded.{" "}
              <button
                type="button"
                className="btn"
                onClick={retrySamples}
              >
                Retry
              </button>
            </p>
          )}
        </section>
      )}
      <BootMmioSettings board={board} config={bootConfig} live={liveBoot} storedRom={storedRom} {...settingsControls} warnings={mmioWarnings} notice={bootNotice} onMmio={setMmioPolicy} onRom={setBootRom} onDirect={clearBootRom} />
      <BusDevices board={board} {...settingsControls} {...busDevices} specs={bootConfig.devices} onChange={setBusDevices} />
      {ethernet && <EthernetPanel board={board} capture={capture} onClear={clearCapture}
        plugged={plugged} pending={pendingEthernet}
        disabledReason={scenarioBusy ? "Cable locked while a scenario runs" : !inputEnabled ? "Load firmware to change the cable" : undefined}
        onCable={plugged => sendBoardInput({ kind: "ethernet", plugged })} />}
    </>
  );
}

type RecordingToolsProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "recording" | "sysClkHz" | "tick" | "running" |
  "scenario" | "liveBoot" | "loaded" | "resetAvailable" |
  "runScenario" | "stopScenario" | "compileScenario" | "requestScenarioTypes"
> & Pick<ReturnType<typeof useSampleLoader>,
  "samples" | "source" | "loadSelectedSample"
> & {
  board: Board;
  inputEnabled: boolean;
  buttons: string[];
  onButton: (name: string, pressed: boolean) => void;
  openRecordedScenario: (source: string) => void;
  scenarioSource: string;
  setScenarioSource: (source: string) => void;
  openShared: boolean;
  scenarioOpenRequest: number;
  markTouched: () => void;
};

export function RecordingTools({
  board, inputEnabled, buttons, onButton,
  openRecordedScenario, scenarioSource, setScenarioSource, openShared,
  scenarioOpenRequest, markTouched, recording, sysClkHz,
  tick, running, scenario, liveBoot,
  loaded, resetAvailable, runScenario, stopScenario,
  compileScenario, requestScenarioTypes, samples, source,
  loadSelectedSample,
}: RecordingToolsProps) {
  return (
    <>
      <RecordedInputs
        board={board}
        recording={recording ?? initialRecording()}
        sysClkHz={sysClkHz}
        endTick={tick}
        buttons={buttons}
        enabled={inputEnabled}
        running={running}
        onButton={onButton}
        onOpenScenario={scenario ? openRecordedScenario : undefined}
        liveBoot={liveBoot}
      />
      {scenario && <ScenarioPanel
        board={board}
        source={scenarioSource}
        onSourceChange={setScenarioSource}
        openShared={openShared}
        openRequest={scenarioOpenRequest}
        samples={samples}
        loadedSampleId={source?.kind === "sample" ? source.sample.id : undefined}
        loadSample={loadSelectedSample}
        loaded={loaded && resetAvailable}
        running={running}
        sysClkHz={sysClkHz}
        tick={tick}
        scenario={scenario}
        runScenario={(source, options) => { markTouched(); runScenario(source, options); }}
        stopScenario={stopScenario}
        compileScenario={compileScenario}
        requestScenarioTypes={requestScenarioTypes}
      />}
    </>
  );
}
