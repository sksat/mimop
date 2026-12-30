import { validComponentSpecs, isControl } from "./connected/specs";
import type { Board } from "./wasm";
import { isKnownBoard } from "./boards";

export interface Sample {
  components?: string[];
  at?: Record<string, {x:number;y:number}>;
  seed?: string;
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

export function isSampleProject(sample: Pick<Sample, "components" | "scenario">) {
  return !!(sample.components?.length || sample.scenario);
}

const base = `${import.meta.env.BASE_URL}firmware/`;
let manifestPromise: Promise<Sample[]> | undefined;

const text = (value: unknown): value is string => typeof value === "string" && value.length > 0;

const projects = import.meta.glob<string>("../samples/**/mimop.toml", { query: "?raw", import: "default", eager: true });

export async function readProject(source: string) {
  const {initWasm, parse_project} = await import("./wasm");
  await initWasm();
  const project = JSON.parse(parse_project(source)) as Required<Pick<Sample, "title"|"description"|"boards"|"components"|"at"|"file">> & {scenario:string|null;seed:string|null};
  if (!isKnownBoard(project.boards[0]) || !validComponentSpecs(project.components)) throw Error("Unsupported board or components.");
  return {...project, scenario:project.scenario ?? undefined, seed:project.seed ?? undefined};
}

type Distribution = Pick<Sample, "id"|"file"|"license"|"size"|"source"|"sha256"> & {projects:string[]};

function valid(value: unknown): value is Distribution {
  if (!value || typeof value !== "object") return false;
  const sample = value as Partial<Distribution>;
  return (
    Array.isArray(sample.projects) && sample.projects.every(text) &&
    text(sample.id) && /^[a-z0-9-]+$/.test(sample.id) &&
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
  const samples: Sample[] = [];
  for (const {projects: paths, ...entry} of data.samples.filter(valid)) {
    // The CLI fixture builds s1.elf locally. Its catalogue build is scenario-s1.elf.
    if (entry.id === "scenario-s1") {
      const press = await readProject((await import("../../examples/press/mimop.toml?raw")).default);
      samples.push({ ...entry, ...press, id: "press", file: entry.file });
    }
    for (const path of paths) {
      const source = projects["../samples/" + path];
      if (!source) continue;
      const project = await readProject(source);
      if (project.file === entry.file) samples.push({...entry, ...project});
    }
  }
  return samples;
}

export async function getSamplesForBoard(board?: Board): Promise<Sample[]> {
  manifestPromise ??= manifest().catch((error) => {
    manifestPromise = undefined;
    throw error;
  });
  if (!board) return manifestPromise;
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
  if (file === "press.ts") return (await import("../../examples/press/press.ts?raw")).default;
  const response = await fetch(base + file);
  if (!response.ok) throw Error(`Could not fetch ${file} (${response.status}).`);
  return response.text();
}

export function sampleComponents(sample: Sample) {
  const labels = (sample.components ?? []).filter(s => !isControl(s)).map((spec) =>
    spec.startsWith("st7789,") ? "ST7789 display" : spec.split(",")[0],
  );
  for (const kind of ["joystick", "button"]) {
    const count = sample.components?.filter((s) => s.startsWith(kind + ",")).length;
    if (count) labels.push(`${count} ${kind}${count > 1 ? "s" : ""}`);
  }
  return labels.join(", ");
}
