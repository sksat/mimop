import { useRef, useState } from "react";
import type { Board } from "../wasm";
import { boardSoc, type BootConfig, type LiveBoot, type MmioPolicy, type RomInfo } from "../boot/bootConfig";
import { isAvr } from "../nativeBoard";
import { RomFilePicker } from "./RomFilePicker";

interface Props {
  board: Board;
  config: BootConfig;
  live: LiveBoot;
  storedRom?: RomInfo | null;
  running: boolean;
  busy: boolean;
  disabledReason?: string;
  warnings: string[];
  notice?: string | null;
  onMmio: (policy: MmioPolicy) => void;
  onRom: (bytes: Uint8Array) => void;
  onDirect: () => void;
}

export function BootMmioSettings({ board, config, live, storedRom, running, busy, disabledReason, warnings, notice, onMmio, onRom, onDirect }: Props) {
  const pickerButton = useRef<HTMLButtonElement>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const disabled = running || busy || !!disabledReason;
  const reason = disabledReason ?? (running ? "Pause the emulator before changing settings" : busy ? "Wait for loading to finish" : undefined);
  const soc = boardSoc(board);
  const info = config.bootRom ?? storedRom;
  const pending = config.mmio !== live.mmio || (config.bootRom?.sha256 ?? null) !== (live.mode === "rom-flash" ? live.sha256 : null);
  return <details className="boot-mmio-settings" aria-label="Boot & MMIO settings">
    <summary>Boot &amp; MMIO <span className="boot-summary-badges">
      {live.mmio === "lenient" && <span className="boot-badge">lenient</span>}
      {live.mode === "rom-flash" && <span className="boot-badge">ROM {live.stepping}</span>}
    </span></summary>
    <div className="boot-mmio-body">
      <label>MMIO policy <select className="speed-select" aria-label="MMIO policy" value={config.mmio} disabled={disabled} title={reason} onChange={(e) => onMmio(e.target.value as MmioPolicy)}>
        <option value="strict">Strict</option><option value="lenient">Lenient</option>
      </select></label>
      <p className="boot-hint">{isAvr(board) ? "Lenient: unmodelled accesses are tolerated without per-register warnings." : "Lenient: unmodelled peripheral registers act as plain storage and log a warning on first access; slower."}</p>
      {soc && <>
        <label>Boot mode <select className="speed-select" aria-label="Boot mode" value={config.bootRom ? "rom" : "direct"} disabled={disabled} title={reason} onChange={(e) => e.target.value === "direct" ? onDirect() : pickerButton.current?.click()}>
          <option value="direct">Direct ELF</option><option value="rom">Boot ROM → flash</option>
        </select></label>
        <RomFilePicker buttonRef={pickerButton} label="Select boot ROM" inputLabel="Boot ROM file" expectedSize={soc === "rp2040" ? 16384 : 32768} disabled={disabled} onError={setFileError} onRom={(bytes) => { setFileError(null); onRom(bytes); }} />
        <p className="boot-hint">Boot ROM images are not bundled; select your own copy (e.g. fetched with scripts/fetch-{soc}-bootrom.sh). It stays in this tab.</p>
        <p className="boot-hint">{soc === "rp2040" ? "RP2040 ROM contains bootrom/mufplib.S and mufplib-double.S. Raspberry Pi licenses them only for use on an RP2040 component; Mark Owen also offers them under GPLv2. You are responsible for choosing a licence that permits emulator use of the image." : "RP2350 ROM (pico-bootrom-rp2350 and its submodules) is BSD-3-Clause licensed."}</p>
        {info && <p className="boot-hint">{info.soc.toUpperCase()} {info.stepping} · SHA-256 {info.sha256.slice(0, 12)} · {info.known ?? "Unknown ROM: not one of the pinned official ROM images"}</p>}
      </>}
      {reason && <p className="boot-hint">{reason}</p>}
      {notice && <p role="status" className="boot-hint">{notice}</p>}
      {fileError && <p role="alert" className="boot-hint">{fileError}</p>}
      {pending && <p className="boot-hint">Pending (reload to apply)</p>}
      {!pending && (live.mode === "rom-flash" || live.mmio === "lenient") && <p className="boot-hint">Active</p>}
      {live.mmio === "lenient" && !isAvr(board) && <details><summary>MMIO warnings ({warnings.length})</summary><ul>{warnings.map((warning, index) => <li key={`${index}-${warning}`}>{warning}</li>)}</ul></details>}
    </div>
  </details>;
}
