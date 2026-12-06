import type { Board } from "./wasm";
import { BOARDS } from "./boards";

export interface Sample {
  id: string;
  boards: Board[];
  title: string;
  description: string;
  file: string;
  size: number;
  sha256: string;
  license: "MPL-2.0" | "MPL-2.0 AND MIT";
  source: string[];
}

const base = `${import.meta.env.BASE_URL}firmware/`;
let manifestPromise: Promise<Sample[]> | undefined;

const text = (value: unknown): value is string =>
  typeof value === "string" && value.length > 0;

function valid(value: unknown): value is Sample {
  if (!value || typeof value !== "object") return false;
  const sample = value as Partial<Sample>;
  return (
    text(sample.id) &&
    /^[a-z0-9-]+$/.test(sample.id) &&
    Array.isArray(sample.boards) &&
    sample.boards.length > 0 &&
    sample.boards.every(
      (board: unknown) =>
        text(board) && BOARDS.some((entry) => entry.id === board),
    ) &&
    text(sample.title) &&
    text(sample.description) &&
    text(sample.file) &&
    /^[a-z0-9-]+\.elf$/.test(sample.file) &&
    typeof sample.size === "number" &&
    Number.isSafeInteger(sample.size) &&
    sample.size > 0 &&
    text(sample.sha256) &&
    /^[a-f0-9]{64}$/.test(sample.sha256) &&
    (sample.license === "MPL-2.0" || sample.license === "MPL-2.0 AND MIT") &&
    Array.isArray(sample.source) &&
    sample.source.every(text)
  );
}

async function manifest(): Promise<Sample[]> {
  const response = await fetch(`${base}manifest.json`);
  if (!response.ok) {
    throw Error(`Could not fetch sample manifest (${response.status})`);
  }
  const value: unknown = await response.json();
  if (!value || typeof value !== "object") {
    throw Error("Invalid sample manifest");
  }
  const data = value as { version?: unknown; samples?: unknown };
  if (data.version !== 1 || !Array.isArray(data.samples)) {
    throw Error("Invalid sample manifest");
  }
  return data.samples.filter(valid);
}

export async function getSamplesForBoard(board: Board): Promise<Sample[]> {
  manifestPromise ??= manifest().catch((error) => {
    manifestPromise = undefined;
    throw error;
  });
  return (await manifestPromise).filter((sample) =>
    sample.boards.includes(board),
  );
}

export async function loadSample(sample: Sample): Promise<Uint8Array> {
  const response = await fetch(`${base}${sample.file}`);
  if (!response.ok) {
    throw Error(`Could not fetch ${sample.file} (${response.status}).`);
  }
  const bytes = new Uint8Array(await response.arrayBuffer());
  if (bytes.length !== sample.size) {
    throw Error(
      `Sample size mismatch for ${sample.file}. Rebuild samples and reload the page.`,
    );
  }
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  const hex = Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
  if (hex !== sample.sha256) {
    throw Error(
      `Sample checksum mismatch for ${sample.file}. Rebuild samples and reload the page.`,
    );
  }
  return bytes;
}
