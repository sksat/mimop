import { useRef, type Ref } from "react";

export function RomFilePicker({ label, inputLabel, expectedSize, disabled = false, buttonRef, onRom, onError }: {
  label: string;
  inputLabel: string;
  expectedSize: number;
  disabled?: boolean;
  buttonRef?: Ref<HTMLButtonElement>;
  onRom: (bytes: Uint8Array) => void;
  onError: (message: string) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  return <>
    <button ref={buttonRef} type="button" className="btn" disabled={disabled} onClick={() => input.current?.click()}>{label}</button>
    <input ref={input} className="rom-file-input" hidden type="file" accept=".bin,.rom" aria-label={inputLabel} disabled={disabled} onChange={(event) => {
      const file = event.target.files?.[0];
      event.target.value = "";
      if (!file) return;
      if (file.size !== expectedSize) { onError(`Boot ROM must be ${expectedSize} bytes; selected file is ${file.size} bytes.`); return; }
      void file.arrayBuffer().then((buffer) => onRom(new Uint8Array(buffer))).catch(() => onError("Could not read the boot ROM file."));
    }} />
  </>;
}
