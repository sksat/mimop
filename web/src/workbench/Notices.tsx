import type { RefObject } from "react";
import type { Board } from "../wasm";
import { SharedLinkNotice } from "../components/SharedLinkNotice";
import { RomFilePicker } from "../components/RomFilePicker";
import { boardSoc } from "../boot/bootConfig";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import type { useSampleLoader } from "../hooks/useSampleLoader";
import type { useApplySharedState } from "../hooks/useApplySharedState";

type NoticesProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "setBootRomForRestore" | "bootSettingBusy" | "setBootRom" | "sampleError" |
  "dismissSampleError"
> & Pick<ReturnType<typeof useSampleLoader>,
  "retry"
> & {
  board: Board;
  updated: boolean;
  loadBusy: boolean;
  linkRomMissing: boolean;
  incomingError: string | undefined;
  onDismissIncomingError: () => void;
  shareRef: RefObject<HTMLButtonElement | null>;
  shared: ReturnType<typeof useApplySharedState>;
  linkComponentsRejected: string | null;
  requiredRom: string | undefined;
  linkRomMismatch: string | null;
  bootDirect: () => void;
  romFileError: string | null;
  setRomFileError: (error: string | null) => void;
};

export function Notices({
  board, updated, loadBusy, linkRomMissing, incomingError,
  onDismissIncomingError, shareRef, shared, linkComponentsRejected,
  requiredRom, linkRomMismatch, bootDirect, romFileError,
  setRomFileError, setBootRomForRestore, bootSettingBusy, setBootRom,
  sampleError, dismissSampleError, retry,
}: NoticesProps) {
  return (
    <>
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
      {shared.needsRom && <div className="notice notice-info shared-rom-notice">Required boot ROM for shared snapshot <RomFilePicker label="Select boot ROM" inputLabel="Shared snapshot boot ROM file" expectedSize={boardSoc(board) === "rp2040" ? 16384 : 32768} onError={setRomFileError} onRom={(bytes) => { setRomFileError(null); setBootRomForRestore(bytes); }} /></div>}
      {linkComponentsRejected && <div className="notice notice-info" role="status">The link&apos;s components were not connected: {linkComponentsRejected}</div>}
      {linkRomMissing && <div className="notice notice-info shared-rom-notice" role="status">This link requires boot ROM {requiredRom?.slice(0, 12)}. Select that ROM to load the firmware. <RomFilePicker label="Select boot ROM" inputLabel="Link boot ROM file" expectedSize={boardSoc(board) === "rp2040" ? 16384 : 32768} disabled={bootSettingBusy || loadBusy} onError={setRomFileError} onRom={(bytes) => { setRomFileError(null); setBootRom(bytes); }} /> {linkRomMismatch && <span>Selected ROM {linkRomMismatch.slice(0, 12)} does not match the link&apos;s {requiredRom?.slice(0, 12)}.</span>} <button type="button" disabled={bootSettingBusy || loadBusy} onClick={bootDirect}>Boot direct instead</button></div>}
      {romFileError && <p role="alert">{romFileError}</p>}
      {updated && (
        <div className="notice notice-error" role="alert">
          <span>mimop has been updated, so this page can no longer load its files.</span>
          <button type="button" onClick={() => location.reload()}>Reload</button>
        </div>
      )}
      {sampleError && !updated && (
        <div className="notice notice-error" role="alert">
          <span>{sampleError}</span>
          <button
            type="button"
            onClick={() => {
              if (!loadBusy) retry();
            }}
            aria-disabled={loadBusy}
          >
            Try again
          </button>
          <button
            type="button"
            aria-label="Dismiss sample error"
            onClick={dismissSampleError}
          >
            Dismiss
          </button>
        </div>
      )}
    </>
  );
}

/** What the PC shows while the board is in BOOTSEL mode. */
export function BootDriveNotice({ drive, chooseFile }: { drive: string; chooseFile?: () => void }) {
  return (
    <div className="notice notice-info" role="status">
      <span>BOOTSEL mode, USB drive {drive}.{chooseFile && " Drop a .uf2 file on this page."}</span>
      {chooseFile && <button type="button" onClick={chooseFile}>Choose file…</button>}
    </div>
  );
}

type RuntimeNoticesProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "error" | "dismissError" | "warning" | "dismissWarning"
>;

export function RuntimeNotices({
  error, dismissError, warning, dismissWarning,
}: RuntimeNoticesProps) {
  return (
    <>
      {error && (
        <div className="notice notice-error" role="alert">
          <span>{error}</span>
          <button
            type="button"
            aria-label="Dismiss error"
            onClick={dismissError}
          >
            Dismiss
          </button>
        </div>
      )}
      {warning && (
        <div className="notice notice-info" role="status">
          <span>{warning}</span>
          <button
            type="button"
            aria-label="Dismiss notice"
            onClick={dismissWarning}
          >
            Dismiss
          </button>
        </div>
      )}
    </>
  );
}
