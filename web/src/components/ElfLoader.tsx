import { useCallback, useRef, useState } from "react";

interface ElfLoaderProps {
  onLoad: (data: Uint8Array) => void;
  disabled: boolean;
}

export function ElfLoader({ onLoad, disabled }: ElfLoaderProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  const [dragging, setDragging] = useState(false);

  const handleFile = useCallback(
    (file: File) => {
      file.arrayBuffer().then((buf) => {
        onLoad(new Uint8Array(buf));
      });
    },
    [onLoad],
  );

  const handleChange = useCallback(
    (e: React.ChangeEvent<HTMLInputElement>) => {
      const file = e.target.files?.[0];
      if (file) handleFile(file);
    },
    [handleFile],
  );

  const handleDrop = useCallback(
    (e: React.DragEvent) => {
      e.preventDefault();
      setDragging(false);
      const file = e.dataTransfer.files[0];
      if (file) handleFile(file);
    },
    [handleFile],
  );

  return (
    <div
      onDragOver={(e) => {
        e.preventDefault();
        setDragging(true);
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={handleDrop}
      style={{
        border: `2px dashed ${dragging ? "#4a9eff" : "#555"}`,
        borderRadius: 8,
        padding: "16px 24px",
        textAlign: "center",
        cursor: disabled ? "not-allowed" : "pointer",
        opacity: disabled ? 0.5 : 1,
        transition: "border-color 0.2s",
      }}
      onClick={() => !disabled && inputRef.current?.click()}
    >
      <input
        ref={inputRef}
        type="file"
        accept=".elf,.bin"
        onChange={handleChange}
        style={{ display: "none" }}
        disabled={disabled}
      />
      <p style={{ margin: 0 }}>
        Drop ELF file here or click to select
      </p>
    </div>
  );
}
