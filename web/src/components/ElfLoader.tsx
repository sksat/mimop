import { MAX_ARCHIVE } from "../projectZip";
import {sampleComponents} from "../samples";
import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import { hasStateMagic } from "../share/stateEnvelope";
import { MAX_STATE_BYTES } from "../share/link";
import type { Sample } from "../samples";
import type { EmulatorUiState } from "../hooks/emulatorUiState";

interface ElfLoaderProps {
  onSaveProject?: ()=>Promise<void>;
  popover?: boolean;
  onSnapshot?: (bytes: Uint8Array) => Promise<void>;
  inputRef?: RefObject<HTMLInputElement | null>;
  retryRef?: RefObject<HTMLButtonElement | null>;
  samples?: Sample[];
  currentSample?: string;
  retrySamples?: () => void;
  onLoadSample?: (sample: Sample) => Promise<void>;
  onOpenFile?: () => void;
  onFileChosen?: () => void;
  state: EmulatorUiState;
  fileName: string | null;
  loadError: string | null;
  loadErrorKind: "read" | "load" | null;
  disabled: boolean;
  loadInProgress?: boolean;
  onBeginRead?: () => boolean;
  onReadingChange?: (reading: boolean) => void;
  onLoad: (data: Uint8Array, name: string) => void;
  onReadError: (name: string, message: string) => void;
  onRetry: () => void;
}

export function ElfLoader({
  popover = false, onSaveProject,
  onSnapshot,
  inputRef: sharedInputRef,
  retryRef,
  samples = [],
  currentSample, retrySamples,
  onLoadSample,
  onOpenFile,
  onFileChosen,
  state,
  fileName,
  loadError,
  loadErrorKind,
  disabled,
  loadInProgress = false,
  onBeginRead,
  onReadingChange,
  onLoad,
  onReadError,
  onRetry,
}: ElfLoaderProps) {
  const [saveError,setSaveError] = useState("");
  const localInputRef = useRef<HTMLInputElement>(null);
  const inputRef = sharedInputRef ?? localInputRef;
  const lastFileRef = useRef<File | null>(null);
  const dragDepth = useRef(0);
  const [dragging, setDragging] = useState(false);
  const [readingName, setReadingName] = useState<string | null>(null);
  const [dropMessage, setDropMessage] = useState<string | null>(null);
  const dropTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const blocked =
    disabled || loadInProgress || state === "loading" || readingName !== null;
  const blockedReason =
    loadInProgress || state === "loading" || readingName !== null
      ? "Wait for firmware to finish loading"
      : "Pause the emulator to load other firmware";
  useEffect(() => {
    if (dropTimer.current) clearTimeout(dropTimer.current);
    setDropMessage(null);
  }, [blocked, state]);

  const notifyBlocked = useCallback(() => {
    setDropMessage(blockedReason);
    if (dropTimer.current) clearTimeout(dropTimer.current);
    dropTimer.current = setTimeout(() => setDropMessage(null), 5000);
  }, [blockedReason]);

  const readFile = useCallback(
    async (file: File, fromInput = false) => {
      if (blocked) {
        notifyBlocked();
        return;
      }
      if (onBeginRead && !onBeginRead()) {
        notifyBlocked();
        return;
      }
      if (fromInput) onFileChosen?.();
      lastFileRef.current = file;
      setReadingName(file.name);
      onReadingChange?.(true);
      try {
        if (/\.(zip|toml)$/i.test(file.name) && file.size > MAX_ARCHIVE) throw Error("Project is too large.");
        // Reject oversized snapshots without buffering the whole file.
        if (onSnapshot && file.size > MAX_STATE_BYTES && hasStateMagic(new Uint8Array(await file.slice(0, 8).arrayBuffer()))) {
          throw new Error("Snapshot exceeds the 8 MiB limit.");
        }
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (onSnapshot && hasStateMagic(bytes)) await onSnapshot(bytes);
        else await onLoad(bytes, file.name);
      } catch (error) {
        onReadError(file.name, String(error));
      } finally {
        setReadingName(null);
        onReadingChange?.(false);
      }
    },
    [blocked, notifyBlocked, onBeginRead, onFileChosen, onLoad, onSnapshot, onReadError, onReadingChange],
  );

  useEffect(() => {
    const hasFiles = (event: DragEvent) =>
      Array.from(event.dataTransfer?.types ?? []).includes("Files");
    const enter = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      dragDepth.current += 1;
      setDragging(true);
    };
    const over = (event: DragEvent) => {
      if (hasFiles(event)) event.preventDefault();
    };
    const leave = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      dragDepth.current = Math.max(0, dragDepth.current - 1);
      if (dragDepth.current === 0) setDragging(false);
    };
    const drop = (event: DragEvent) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      dragDepth.current = 0;
      setDragging(false);
      const file = event.dataTransfer?.files[0];
      if (blocked) notifyBlocked();
      else if (file) void readFile(file);
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  }, [blocked, notifyBlocked, readFile]);

  useEffect(
    () => () => {
      if (dropTimer.current) clearTimeout(dropTimer.current);
    },
    [],
  );

  const retry = () => {
    if (loadErrorKind === "read" && lastFileRef.current) {
      void readFile(lastFileRef.current);
    } else {
      onRetry();
    }
  };

  return (
    <div className="elf-loader elf-loader-compact">
      {(state === "loading" || readingName) && (
        <p className="elf-loading">
          <span className="elf-spinner" aria-hidden="true" />
          Loading {readingName ?? fileName}…
        </p>
      )}
      {!popover && state === "no-firmware" && (
        <span className="elf-file-name">None</span>
      )}
      {!popover && state !== "no-firmware" &&
        state !== "loading" &&
        state !== "load-failed" &&
        fileName && <p className="elf-file-name">{fileName}</p>}
      {state === "load-failed" && loadError && (
        <div className="elf-error" role="alert">
          {loadError} Choose another file or try again.
        </div>
      )}
      <div id="firmware-menu" className="popup" popover={popover ? "auto" : undefined}>
      <div className="elf-actions">
        <button
          type="button"
          className="btn elf-choose"
          title={blocked ? blockedReason : undefined}
          aria-disabled={blocked}
          onClick={() => {
            if (blocked) return;
            onOpenFile?.();
            inputRef.current?.click();
          }}
        >
          Open file…
        </button>
        {onSaveProject && <button type="button" className="btn" disabled={blocked} onClick={()=>{
          setSaveError("");
          void onSaveProject().catch(error=>setSaveError(String(error)));
        }}>Save project</button>}
        {saveError && <p role="alert">{saveError}</p>}
      </div>
      {onLoadSample && (
        <section className="elf-samples" aria-labelledby="samples-title">
          <h2 id="samples-title">Samples</h2>
          {samples.map(sample => (
            <button type="button" key={sample.id} className="elf-sample-row"
              data-sample-id={sample.id} aria-current={currentSample === sample.id}
              aria-label={`${sample.title}: ${sample.description} ${sampleComponents(sample)}`.trim()}
              aria-disabled={blocked}
              onClick={() => { if (!blocked) void onLoadSample(sample); }}>
              <span className="elf-sample-title">{sample.title}</span>
              <span className="elf-sample-description">{sample.description}</span>
              {sampleComponents(sample) && <strong>{sampleComponents(sample)}</strong>}
            </button>
          ))}
          {retrySamples && <p className="samples-note">
            Samples could not be loaded. <button type="button" onClick={retrySamples}>Retry</button>
          </p>}
        </section>
      )}
      </div>
      {state === "load-failed" && (
        <button ref={retryRef} type="button" className="btn retry-load"
          onClick={() => { if (!blocked) retry(); }} aria-disabled={blocked}>
          Try again
        </button>
      )}
      {dropMessage && (
        <p className="elf-drop-message" role="status">
          {dropMessage}
        </p>
      )}
      <input
        ref={inputRef}
        className="elf-file-input"
        type="file"
        accept=".elf,.bin,.state,.toml,.zip"
        aria-label="Firmware file"
        disabled={blocked}
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file) void readFile(file, true);
          event.target.value = "";
        }}
      />
      {dragging && (
        <div className="elf-drop-overlay" aria-hidden="true">
          {blocked ? blockedReason : "Drop file to load"}
        </div>
      )}
    </div>
  );
}
