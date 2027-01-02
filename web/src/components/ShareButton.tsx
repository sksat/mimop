import { useEffect, useRef, type RefObject } from "react";
import type { ShareStatus } from "../hooks/useShareLink";

interface Props {
  share: () => void | Promise<void>;
  shareWithoutFirmware: () => void | Promise<void>;
  shareWithoutScenario: () => void | Promise<void>;
  shareWithoutState?: () => void | Promise<void>;
  shareWithoutDropped?: () => void | Promise<void>;
  downloadState?: () => void | Promise<void>;
  hasScenario: boolean;
  includeScenario: boolean;
  setIncludeScenario: (value: boolean) => void;
  includeState?: boolean;
  setIncludeState?: (value: boolean) => void;
  stateEnabled?: boolean;
  status: ShareStatus;
  dismiss: () => void;
  buttonRef?: RefObject<HTMLButtonElement | null>;
}

export function ShareButton({ share, shareWithoutFirmware, shareWithoutScenario, shareWithoutState, shareWithoutDropped, downloadState, hasScenario, includeScenario, setIncludeScenario, includeState = false, setIncludeState, stateEnabled = false, status, dismiss, buttonRef }: Props) {
  const urlInput = useRef<HTMLInputElement>(null);
  const localButtonRef = useRef<HTMLButtonElement>(null);
  const shareButton = buttonRef ?? localButtonRef;
  const sizeLimit = status.kind === "too-large"
    ? status.field === "scenario"
      ? status.limit === "raw" ? "64 KiB" : "16 KiB"
      : status.field === "fragment" ? "48 KiB"
        : status.field === "state" ? status.limit === "raw" ? "8 MiB" : "40 KiB"
        : status.limit === "raw" ? "1 MiB" : "32 KiB"
    : "";

  useEffect(() => {
    if (status.kind === "copy-failed") urlInput.current?.focus();
  }, [status]);

  return (
    <div className="share-control">
      <label>
        <input
          type="checkbox"
          checked={includeState}
          aria-disabled={!stateEnabled}
          aria-describedby={!stateEnabled ? "include-state-hint" : undefined}
          onChange={(event) => { if (stateEnabled) setIncludeState?.(event.target.checked); }}
        />
        Include snapshot
      </label>
      {!stateEnabled && <span id="include-state-hint" className="visually-hidden">Pause a loaded emulator to include a snapshot</span>}
      {hasScenario && <label><input type="checkbox" checked={includeScenario} onChange={(event) => setIncludeScenario(event.target.checked)} /> Include scenario</label>}
      <button ref={shareButton} type="button" className="btn" onClick={() => void share()}>
        Copy link
      </button>
      {downloadState && (
        <button type="button" className="btn" aria-disabled={!stateEnabled}
          title={stateEnabled ? "The firmware, memory, registers and time at this moment, as a file" : "Load firmware or a snapshot and pause the emulator first"}
          onClick={() => { if (stateEnabled) void downloadState(); }}>
          Save snapshot…
        </button>
      )}
      <div
        role="status"
        aria-live="polite"
        aria-label="Share status"
        className={status.kind === "idle"
          ? ""
          : `notice ${status.kind === "error" ? "notice-error" : "notice-info"}`}
      >
        {status.kind === "copied" && <span>Link copied: {status.description}.</span>}
        {status.kind === "too-large" && (
          <span>
            {`This ${status.field === "state" ? "snapshot" : status.field} does not fit in a link: ${status.limit === "raw" ? "raw" : "encoded"} it needs ${Math.ceil(status.sizeBytes / 1024)} KiB, the limit is ${sizeLimit}. `}
            {status.drop !== undefined && shareWithoutDropped ? status.drop && (
              <button
                type="button"
                className="btn"
                onClick={() => { void shareWithoutDropped(); shareButton.current?.focus(); }}
              >
                Copy link without {status.drop === "state" ? "snapshot" : status.drop}
              </button>
            ) : (
              <button
                type="button"
                className="btn"
                onClick={() => { void (status.field === "scenario" ? shareWithoutScenario() : status.field === "state" ? shareWithoutState?.() : shareWithoutFirmware()); shareButton.current?.focus(); }}
              >
                Copy link without {status.field === "scenario" ? "scenario" : status.field === "state" ? "snapshot" : "firmware"}
              </button>
            )}
          </span>
        )}
        {status.kind === "copy-failed" && (
          <span>
            Copy failed. Copy this link:{" "}
            <input
              ref={urlInput}
              aria-label="Share link"
              readOnly
              value={status.url}
              onFocus={(event) => event.currentTarget.select()}
            />
          </span>
        )}
        {status.kind === "error" && <span>{status.message}</span>}
        {status.kind !== "idle" && (
          <button
            type="button"
            className="btn"
            aria-label="Dismiss share notice"
            onClick={() => { dismiss(); shareButton.current?.focus(); }}
          >
            Dismiss
          </button>
        )}
      </div>
    </div>
  );
}
