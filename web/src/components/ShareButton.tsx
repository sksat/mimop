import { useEffect, useRef } from "react";
import type { ShareStatus } from "../hooks/useShareLink";

interface Props {
  share: () => void | Promise<void>;
  shareWithoutFirmware: () => void | Promise<void>;
  status: ShareStatus;
  dismiss: () => void;
}

export function ShareButton({ share, shareWithoutFirmware, status, dismiss }: Props) {
  const urlInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (status.kind === "copy-failed") urlInput.current?.focus();
  }, [status]);

  return (
    <div className="share-control">
      <button type="button" className="btn" onClick={() => void share()}>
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
        {status.kind === "copied" && <span>Link copied to clipboard.</span>}
        {status.kind === "too-large" && (
          <span>
            This firmware is too large to embed in a link
            ({Math.ceil(status.sizeBytes / 1024)} KB).{" "}
            <button
              type="button"
              className="btn"
              onClick={() => void shareWithoutFirmware()}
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
            onClick={dismiss}
          >
            Dismiss
          </button>
        )}
      </div>
    </div>
  );
}
