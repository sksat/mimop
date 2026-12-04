import { useEffect, useRef, type RefObject } from "react";
import type { ShareStatus } from "../hooks/useShareLink";

interface Props {
  share: () => void | Promise<void>;
  shareWithoutFirmware: () => void | Promise<void>;
  status: ShareStatus;
  dismiss: () => void;
  buttonRef?: RefObject<HTMLButtonElement | null>;
}

export function ShareButton({ share, shareWithoutFirmware, status, dismiss, buttonRef }: Props) {
  const urlInput = useRef<HTMLInputElement>(null);
  const localButtonRef = useRef<HTMLButtonElement>(null);
  const shareButton = buttonRef ?? localButtonRef;

  useEffect(() => {
    if (status.kind === "copy-failed") urlInput.current?.focus();
  }, [status]);

  return (
    <div className="share-control">
      <button ref={shareButton} type="button" className="btn" onClick={() => void share()}>
        Share
      </button>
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
            {status.limit === "raw"
              ? `This firmware does not fit in a link: raw it needs ${Math.ceil(status.sizeBytes / 1024)} KiB, the limit is 1 MiB. `
              : `This firmware does not fit in a link: compressed it needs ${Math.ceil(status.sizeBytes / 1024)} KiB, the limit is 32 KiB. `}
            <button
              type="button"
              className="btn"
              onClick={() => { void shareWithoutFirmware(); shareButton.current?.focus(); }}
            >
              Copy link without firmware
            </button>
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
