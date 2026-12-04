import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";
import type { Sample } from "../samples";
import type { EmulatorUiState } from "../hooks/emulatorUiState";

interface ElfLoaderProps {
  compact?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  boardName: string;
  samples?: Sample[];
  onLoadSample?: (sample: Sample) => Promise<void>;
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
  compact = false,
  inputRef: sharedInputRef,
  boardName,
  samples = [],
  onLoadSample,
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

  const notifyBlocked = useCallback(() => {
    setDropMessage(blockedReason);
    if (dropTimer.current) clearTimeout(dropTimer.current);
    dropTimer.current = setTimeout(() => setDropMessage(null), 5000);
  }, [blockedReason]);

  const readFile = useCallback(
    async (file: File) => {
      if (blocked) {
        notifyBlocked();
        return;
      }
      if (onBeginRead && !onBeginRead()) {
        notifyBlocked();
        return;
      }
      lastFileRef.current = file;
      setReadingName(file.name);
      onReadingChange?.(true);
      try {
        onLoad(new Uint8Array(await file.arrayBuffer()), file.name);
      } catch (error) {
        onReadError(file.name, String(error));
      } finally {
        setReadingName(null);
        onReadingChange?.(false);
      }
    },
    [blocked, notifyBlocked, onBeginRead, onLoad, onReadError, onReadingChange],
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
    <div className={compact ? "elf-loader elf-loader-compact" : "elf-loader"}>
      {!compact && (state === "no-firmware" || state === "load-failed") && (
        <div className="elf-empty">
          <h2>Load firmware to start</h2>
          <p>
            Choose an ELF file built for {boardName}, or drop it anywhere on
            this page.
          </p>
        </div>
      )}
      {(state === "loading" || readingName) && (
        <p className="elf-loading">
          <span className="elf-spinner" aria-hidden="true" />
          Loading {readingName ?? fileName}…
        </p>
      )}
      {compact && state === "no-firmware" && (
        <span className="elf-file-name">None</span>
      )}
      {state !== "no-firmware" &&
        state !== "loading" &&
        state !== "load-failed" &&
        fileName && <p className="elf-file-name">{fileName}</p>}
      {state === "load-failed" && loadError && (
        <div className="elf-error" role="alert">
          {loadError} Choose another file or try again.
        </div>
      )}
      <div className="elf-actions">
        <button
          type="button"
          className="btn elf-choose"
          disabled={blocked}
          onClick={() => inputRef.current?.click()}
        >
          {compact ? "Open ELF…" : "Choose ELF file"}
        </button>
        {state === "load-failed" && (
          <button
            type="button"
            className="btn"
            onClick={retry}
            disabled={blocked}
          >
            Try again
          </button>
        )}
      </div>
      {samples.length > 0 &&
        onLoadSample &&
        (!compact && (state === "no-firmware" || state === "load-failed") ? (
          <div
            className="elf-samples"
            role="group"
            aria-labelledby="sample-group-label"
          >
            <p id="sample-group-label">Try a sample</p>
            {samples.map((sample) => (
              <button
                key={sample.id}
                type="button"
                className="elf-sample-row"
                aria-label={`${sample.title}: ${sample.description}`}
                disabled={blocked}
                onClick={() => void onLoadSample(sample)}
              >
                <span className="elf-sample-title">{sample.title}</span>
                <span className="elf-sample-description">
                  {sample.description}
                </span>
              </button>
            ))}
          </div>
        ) : (
          <label>
            <span className="visually-hidden">Try a sample</span>
            <select
              className="speed-select"
              disabled={blocked}
              value=""
              onChange={(event) => {
                const sample = samples.find(
                  (item) => item.id === event.target.value,
                );
                if (sample) void onLoadSample(sample);
              }}
            >
              <option value="">Try a sample</option>
              {samples.map((sample) => (
                <option key={sample.id} value={sample.id}>
                  {sample.title}
                </option>
              ))}
            </select>
          </label>
        ))}
      {blocked && !compact && <p className="elf-hint">{blockedReason}</p>}
      {dropMessage && (
        <p className="elf-drop-message" role="status">
          {dropMessage}
        </p>
      )}
      <input
        ref={inputRef}
        className="elf-file-input"
        type="file"
        accept=".elf,.bin"
        aria-label="Firmware file"
        disabled={blocked}
        onChange={(event) => {
          const file = event.target.files?.[0];
          if (file) void readFile(file);
          event.target.value = "";
        }}
      />
      {dragging && (
        <div className="elf-drop-overlay" aria-hidden="true">
          Drop ELF file to load
        </div>
      )}
    </div>
  );
}
