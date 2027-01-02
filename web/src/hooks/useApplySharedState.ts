import { useEffect, useRef, useState } from "react";
import { getBoardInfo } from "../boards";
import type { Sample } from "../samples";
import type { SharedState } from "../share/link";
import type { SpeedTarget } from "../session/protocol";
import type { BoardInputAction } from "../session/protocol";
import type { InputCapabilities } from "../recording/types";
import { adcChannelLabel, adcFullScaleMillivolts, clampMillivolts, formatMillivolts } from "../components/board/adcInput";
import type { BootConfig } from "../boot/bootConfig";
import { RequiredBootRomError, requiredRomMismatch } from "../boot/requiredRom";

interface Loader {
  loadSampleById: (id: string,wiring?:string[],skipDraft?:boolean) => Promise<Sample | false>;
  fetchSampleById?: (id: string) => Promise<{ sample: Sample; bytes: Uint8Array } | false>;
  rememberAttachedSample?: (sample: Sample) => void;
  rememberAttachedFile?: (name: string, bytes: Uint8Array) => void;
  loadFile: (bytes: Uint8Array, name: string, fixedSysClock?: boolean) => void;
}

interface Emulator {
  wasmReady: boolean;
  loaded: boolean;
  fileName: string | null;
  loadError: string | null;
  sampleError: string | null;
  uiState: string;
  setTargetSpeed: (speed: SpeedTarget) => void;
  sendBoardInput?: (action: BoardInputAction) => void;
  inputCaps?: InputCapabilities | null;
  recording?: { analog: Readonly<Record<number, number>> };
  restoreState?: (data: Uint8Array, firmware?: { name: string; bytes: Uint8Array }) => Promise<{ firmware: string | null; tick: number }>;
  bootConfig?: BootConfig;
  loadInProgress?: boolean;
}

interface Notice {
  kind: "info" | "error";
  message: string;
}

export function useApplySharedState(
  state: SharedState | undefined,
  emu: Emulator,
  loader: Loader,
  setScenarioSource: (source: string) => void = () => {},
  /** The page is reading back the address that it wrote. */
  own = false,
) {
  const applied = useRef(false);
  const adcApplied = useRef(false);
  const mounted = useRef(true);
  const [asyncError, setAsyncError] = useState<string | null>(null);
  const [sample, setSample] = useState<Sample | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [appliedReady, setAppliedReady] = useState(false);
  const [restored, setRestored] = useState<{ firmware: string | null; tick: number; sampleTitle?: string; fetchError?: string } | null>(null);
  const [pendingRomRestore, setPendingRomRestore] = useState<{ sha: string; bytes: Uint8Array; firmware?: { name: string; bytes: Uint8Array }; sampleTitle?: string; sample?: Sample } | null>(null);
  const restoreState = emu.restoreState;
  const bootRomSha = emu.bootConfig?.bootRom?.sha256;
  const restoreBusy = emu.loadInProgress;
  const { wasmReady, setTargetSpeed } = emu;
  const { loadSampleById, loadFile, fetchSampleById, rememberAttachedSample, rememberAttachedFile } = loader;

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!state || !wasmReady || applied.current) return;
    applied.current = true;
    queueMicrotask(() => { if (mounted.current) setAppliedReady(true); });
    try {
      if (state.speed !== undefined) setTargetSpeed(state.speed);
      if (state.scn !== undefined) setScenarioSource(state.scn);
      if (state.state && emu.restoreState) {
        let pendingFirmware = state.elf;
        let pendingSampleTitle: string | undefined;
        let pendingSample: Sample | undefined;
        void (async () => {
          let firmware = state.elf;
          let sampleTitle: string | undefined;
          let fetchedSample: Sample | undefined;
          let fetchError: string | undefined;
          if (state.sample && fetchSampleById) {
            try {
              const found = await fetchSampleById(state.sample);
              if (found) { firmware = { name: found.sample.file, bytes: found.bytes }; sampleTitle = found.sample.title; fetchedSample = found.sample; pendingFirmware = firmware; pendingSampleTitle = sampleTitle; pendingSample = fetchedSample; }
              else fetchError = `The shared sample "${state.sample}" is not available.`;
            } catch (error) { fetchError = error instanceof Error ? error.message : String(error); }
          }
          const result = await emu.restoreState!(state.state!, firmware);
          if (result.firmware && fetchedSample) rememberAttachedSample?.(fetchedSample);
          else if (result.firmware && state.elf) rememberAttachedFile?.(state.elf.name, state.elf.bytes);
          if (mounted.current) setRestored({ ...result, sampleTitle, fetchError });
        })().catch((error) => {
          if (!mounted.current) return;
          const message = error instanceof Error ? error.message : String(error);
          if (error instanceof RequiredBootRomError) setPendingRomRestore({ sha: error.requiredBootRom.sha256, bytes: state.state!, firmware: pendingFirmware, sampleTitle: pendingSampleTitle, sample: pendingSample });
          setAsyncError(message);
        });
      } else if (state.elf) {
        loadFile(state.elf.bytes, state.elf.name, ...(state.fixedSysClock ? [true] : []));
      } else if (state.sample) {
        const id = state.sample;
        void (state.components || state.scn !== undefined ? loadSampleById(id,state.components,state.scn !== undefined) : loadSampleById(id)).then((found) => {
          if (!mounted.current) return;
          if (found) setSample(found);
          else setAsyncError(`The shared sample "${id}" is not available for ${getBoardInfo(state.board).displayName}.`);
        }).catch((error) => {
          if (mounted.current) setAsyncError(error instanceof Error ? error.message : String(error));
        });
      }
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      queueMicrotask(() => { if (mounted.current) setAsyncError(message); });
    }
  }, [state, wasmReady, setTargetSpeed, loadSampleById, loadFile, setScenarioSource, emu.restoreState, fetchSampleById, rememberAttachedSample, rememberAttachedFile]);

  useEffect(() => {
    if (!pendingRomRestore || !bootRomSha || restoreBusy || !restoreState) return;
    if (bootRomSha !== pendingRomRestore.sha) return;
    let active = true;
    void restoreState(pendingRomRestore.bytes, pendingRomRestore.firmware).then((result) => {
      if (!active) return;
      if (result.firmware && pendingRomRestore.sample) rememberAttachedSample?.(pendingRomRestore.sample);
      else if (result.firmware && pendingRomRestore.firmware) rememberAttachedFile?.(pendingRomRestore.firmware.name, pendingRomRestore.firmware.bytes);
      setRestored({ ...result, sampleTitle: pendingRomRestore.sampleTitle });
      setPendingRomRestore(null);
      setAsyncError(null);
    }).catch((error) => { if (active) setAsyncError(error instanceof Error ? error.message : String(error)); });
    return () => { active = false; };
  }, [pendingRomRestore, bootRomSha, restoreBusy, restoreState, rememberAttachedSample, rememberAttachedFile]);

  const expectedName = state?.elf?.name ?? sample?.file;
  const firmwareReady = !!expectedName && emu.loaded && emu.fileName === expectedName;
  const { inputCaps, sendBoardInput } = emu;
  useEffect(() => {
    if (!firmwareReady || !state?.adc || !inputCaps || !sendBoardInput || adcApplied.current) return;
    adcApplied.current = true;
    for (const { channel, millivolts } of state.adc) {
      if (((inputCaps.adcChannels >>> channel) & 1) !== 0) sendBoardInput({ kind: "adc", channel, millivolts: clampMillivolts(millivolts, adcFullScaleMillivolts(state.board)) });
    }
  }, [firmwareReady, state, inputCaps, sendBoardInput]);

  let notice: Notice | null = null;
  if (state && wasmReady && appliedReady && !dismissed) {
    const error = pendingRomRestore && bootRomSha && bootRomSha !== pendingRomRestore.sha ? requiredRomMismatch(pendingRomRestore.sha, bootRomSha) : asyncError || emu.sampleError || emu.loadError;
    const board = getBoardInfo(state.board).displayName;
    const speed = state.speed === undefined ? "" : `, speed ${state.speed === "unlimited" ? "Max" : `${state.speed}x`}`;
    const ignored = state.ignored?.length
      ? ` This link also contains data this version cannot use (${state.ignored.join(", ")}); it was ignored.`
      : "";
    const scenario = state.scn !== undefined ? " Scenario source opened in the editor; press Run scenario to start it." : "";
    const missing = state.missing?.length
      ? ` ${state.missing.join(" and ")} did not fit in the address${state.missing.some(part => part !== "scenario") ? "; open the file to continue" : ""}.`
      : "";
    if (error) {
      notice = { kind: "error", message: error };
    } else if (state.state && restored) {
      const attachment = restored.firmware
        ? `${restored.sampleTitle ? `sample "${restored.sampleTitle}"` : `firmware ${restored.firmware}`} attached`
        : "firmware was not attached; Reset and scenario runs need loading firmware";
      const fetchNotice = restored.fetchError ? ` ${restored.fetchError}` : "";
      notice = { kind: "info", message: `Opened from a shared link: ${board}, snapshot at tick ${restored.tick.toLocaleString("en-US")}, ${attachment}. Press Run to continue.${fetchNotice}${scenario}${ignored}` };
    } else if (state.elf || state.sample) {
      if (expectedName && emu.loaded && emu.fileName === expectedName) {
        const content = state.elf
          ? `firmware ${state.elf.name} (embedded in the link, ${(state.elf.bytes.length / 1024).toFixed(1)} KB)`
          : `sample "${sample?.title}"`;
        const supported = state.adc?.filter(({ channel }) => emu.inputCaps && ((emu.inputCaps.adcChannels >>> channel) & 1) !== 0) ?? [];
        const unavailable = state.adc?.filter(({ channel }) => emu.inputCaps && ((emu.inputCaps.adcChannels >>> channel) & 1) === 0) ?? [];
        const acknowledged = supported.filter(({ channel, millivolts }) => emu.recording?.analog[channel] === clampMillivolts(millivolts, adcFullScaleMillivolts(state.board)));
        const analogNotice = `${acknowledged.length ? ` Analog inputs applied: ${acknowledged.map(({ channel, millivolts }) => {
          const clamped = clampMillivolts(millivolts, adcFullScaleMillivolts(state.board));
          return `${adcChannelLabel(state.board, channel)} ${formatMillivolts(clamped)}${clamped !== millivolts ? " (clamped to board ADC reference)" : ""}`;
        }).join(", ")}.` : ""}${unavailable.map(({ channel }) => ` Analog input ${adcChannelLabel(state.board, channel)} is not available on this board; it was ignored.`).join("")}`;
        notice = { kind: "info", message: `Opened from a shared link: ${board}, ${content}${speed}. Press Run to start.${analogNotice}${missing}${scenario}${ignored}` };
      }
    } else {
      notice = { kind: "info", message: `Opened from a shared link: ${board}${speed}. ${missing ? "" : "Load firmware to start."}${missing}${scenario}${ignored}` };
    }
  }

  const ready = notice?.kind === "info";
  if (own && ready && !state?.missing) notice = null;
  return { notice, ready, settled: !state || ready || dismissed, needsRom: pendingRomRestore !== null, dismiss: () => setDismissed(true) };
}
