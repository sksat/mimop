import { registeredBoard } from "./nativeBoard";
import { validComponentSpecs } from "./connected/specs";
import type { Board } from "./wasm";
import { isKnownBoard } from "./boards";
import { readProjectFile } from "./session/worker";

/** One board of a project that has several. */
export interface NetworkBoard {
  id: string;
  board: Board;
  file: string;
  view: string | null;
  components: string[];
  at: Record<string, {x:number;y:number}>;
  fixedSysClock: boolean;
  usbPeer: string | null;
}

/** The boards of a project that run together, and what connects them. */
export interface NetworkPlan {
  boards: NetworkBoard[];
  /** Pins on one wire, as the id of a board and its pin. */
  wires: [string, string][][];
  /** Times in nanoseconds. */
  cables: { boards: string[]; latency: number; jitter: number; seed: string }[];
}

export interface Sample {
  network?: NetworkPlan;
  /** The firmware of each board of a network. */
  parts?: Firmware[];
  peer?: import("./session/protocol").UsbPeer;
  components?: string[];
  at?: Record<string, {x:number;y:number}>;
  seed?: string;
  fixedSysClock?: boolean;
  scenario?: string;
  id: string;
  boards: Board[];
  title: string;
  description: string;
  file: string;
  manifestFile?: string;
  size: number;
  sha256: string;
  license: string;
  source: string[];
}

export function isSampleProject(sample: Pick<Sample, "components" | "scenario" | "network">) {
  return !!(sample.network || sample.components?.length || sample.scenario);
}

const base = `${import.meta.env.BASE_URL}firmware/`;
let manifestPromise: Promise<Sample[]> | undefined;

const text = (value: unknown): value is string => typeof value === "string" && value.length > 0;

const projects = import.meta.glob<string>(["../samples/**/mimop.toml", "../../examples/{press,uart-ping-pong,ethernet-ping-pong}/mimop.toml"], { query: "?raw", import: "default", eager: true });

export async function readProject(source: string) {
  const project = JSON.parse(await readProjectFile(source)) as Required<Pick<Sample, "title"|"description"|"boards"|"components"|"at"|"file"|"fixedSysClock">> & {network?:NetworkPlan;view?:string;scenario:string|null;seed:string|null;usbPeer?:string};
  if (!isKnownBoard(project.boards[0]) && !registeredBoard(project.boards[0])) throw Error("Unknown board " + project.boards[0] + ". Connect its native runner.");
  const unknown = project.network?.boards.find(({ board }) => !isKnownBoard(board));
  if (unknown) throw Error("Unknown board " + unknown.board + ".");
  if (!(project.network?.boards ?? [project]).every(({ components }) => validComponentSpecs(components))) throw Error("Unsupported components.");
  return {...project, scenario:project.scenario ?? undefined, seed:project.seed ?? undefined};
}

type Firmware = Pick<Sample, "file" | "sha256">;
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
  const entries = data.samples.filter(valid);
  for (const {projects: paths, ...entry} of entries) {
    for (const path of paths) {
      const source = projects["../samples/" + path] ?? projects[path];
      if (!source) continue;
      const project = await readProject(source);
      if (project.file !== entry.file) continue;
      if (!project.network) samples.push({...entry, ...project});
      else {
        const parts = project.network.boards.flatMap(({ file }) => entries.find(entry => entry.file === file) ?? []);
        if (parts.length === project.network.boards.length) samples.push({...entry, ...project, id: path.split("/").at(-2)!, parts});
      }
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

export async function loadSample(sample: Firmware): Promise<Uint8Array> {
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
