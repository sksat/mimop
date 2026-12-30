import { validDeviceSpecs, isControl } from "./devices/busDevices";
import type { Board } from "./wasm";
import { isKnownBoard } from "./boards";

export interface Sample {
  devices?: string[];
  controls?: string[];
  /** Where the project puts its parts: the centres of `devices` and then `controls`. */
  layout?: { view?: "parts"; at: [number, number][] };
  scenario?: string;
  id: string;
  boards: Board[];
  title: string;
  description: string;
  file: string;
  size: number;
  sha256: string;
  license: string;
  source: string[];
}

const base = `${import.meta.env.BASE_URL}firmware/`;
let manifestPromise: Promise<Sample[]> | undefined;

const text = (value: unknown): value is string => typeof value === "string" && value.length > 0;

function valid(value: unknown): value is Sample {
  if (!value || typeof value !== "object") return false;
  const sample = value as Partial<Sample>;
  return (
    (sample.devices === undefined || (validDeviceSpecs(sample.devices) && !sample.devices.some(isControl))) &&
    (sample.controls === undefined ||
      (validDeviceSpecs(sample.controls) && sample.controls.every(isControl))) &&
    (sample.layout === undefined ||
      (sample.layout !== null && (sample.layout.view === undefined || sample.layout.view === "parts") &&
        Array.isArray(sample.layout.at) &&
        sample.layout.at.length === (sample.devices?.length ?? 0) + (sample.controls?.length ?? 0) &&
        sample.layout.at.every((at) => Array.isArray(at) && at.length === 2 && at.every(Number.isFinite)))) &&
    (sample.scenario === undefined ||
      (text(sample.scenario) && /^[A-Za-z0-9_-]+\.ts$/.test(sample.scenario))) &&
    text(sample.id) &&
    /^[a-z0-9-]+$/.test(sample.id) &&
    Array.isArray(sample.boards) &&
    sample.boards.length > 0 &&
    sample.boards.every((board: unknown) => text(board) && isKnownBoard(board)) &&
    text(sample.title) &&
    text(sample.description) &&
    text(sample.file) &&
    /^[a-z0-9-]+\.elf$/.test(sample.file) &&
    typeof sample.size === "number" &&
    Number.isSafeInteger(sample.size) &&
    sample.size > 0 &&
    text(sample.sha256) &&
    /^[a-f0-9]{64}$/.test(sample.sha256) &&
    text(sample.license) &&
    sample.license.trim().length > 0 &&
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
  return (await manifestPromise).filter((sample) => sample.boards.includes(board));
}

export async function loadSample(sample: Sample): Promise<Uint8Array> {
  // The browser checks the digest itself: SubtleCrypto is missing on plain HTTP.
  const digest = btoa(String.fromCharCode(...sample.sha256.match(/../g)!.map((byte) => parseInt(byte, 16))));
  const response = await fetch(`${base}${sample.file}`, { integrity: `sha256-${digest}` }).catch(() => {
    throw Error(
      `Could not fetch ${sample.file}, or it differs from the sample list. Rebuild samples and reload the page.`,
    );
  });
  if (!response.ok) {
    throw Error(`Could not fetch ${sample.file} (${response.status}).`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

export async function loadSampleScenario(file: string) {
  const response = await fetch(base + file);
  if (!response.ok) throw Error(`Could not fetch ${file} (${response.status}).`);
  return response.text();
}

export function sampleParts(sample: Sample) {
  const labels = (sample.devices ?? []).map((spec) =>
    spec.startsWith("st7789,") ? "ST7789 display" : spec.split(",")[0],
  );
  for (const kind of ["joystick", "button"]) {
    const count = sample.controls?.filter((s) => s.startsWith(kind + ",")).length;
    if (count) labels.push(`${count} ${kind}${count > 1 ? "s" : ""}`);
  }
  return labels.join(", ");
}

export function partsLayout(sample: Sample | undefined) {
  if (!sample?.layout) return undefined;
  const specs = [...(sample.devices ?? []), ...(sample.controls ?? [])];
  const at = Object.fromEntries(sample.layout.at.map(([x, y], index) => [specs[index], { x, y }]));
  return { id: sample.id, view: sample.layout.view, at };
}
