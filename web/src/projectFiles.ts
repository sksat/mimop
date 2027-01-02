import { nativeBoard } from "./nativeBoard";
import { parseBoardView } from "@sksat/mimop-component-view";
import { saveFile } from "./saveFile";
import { parseSeed } from "./scenario/options";
import { readProject, getSamplesForBoard, loadSample, loadSampleScenario } from "./samples";
import { hasZipMagic, readZip, writeZip } from "./projectZip";
import type { Board } from "./wasm";
import type { Arrangement } from "./workbench/arrangement";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

export async function openProject(board: Board, bytes: Uint8Array, name: string) {
  const files = /\.zip$/i.test(name) || hasZipMagic(bytes) ? await readZip(bytes) : undefined;
  function get(path: string) {
    const file = files?.get(path);
    if (!file) throw Error("Missing project file: " + path);
    return file;
  }
  const project = await readProject(decoder.decode(files ? get("mimop.toml") : bytes));
  const spec = project.usbPeer;
  const peer = spec?.startsWith("board:")
    ? { spec:"board", bytes:get(spec.slice(6)) }
    : spec ? { spec, bytes:new Uint8Array() } : undefined;
  if (project.network) {
    if (!files) throw Error("Open a ZIP that contains the firmware of all boards.");
    if (project.network.boards.some(({ usbPeer }) => usbPeer?.startsWith("board:"))) throw Error("The browser does not support a board as usb_peer here.");
    const parts = project.network.boards.map(({ file }) => get(file));
    return { project, bytes: parts[0], parts };
  }
  const target = project.boards.includes(board) ? board : project.boards[0];
  if (project.view) {
    const bytes=get(project.view);
    if(bytes.length>512*1024) throw Error("Board view is too large.");
    parseBoardView(JSON.parse(decoder.decode(bytes)));
  }
  if (files)
    return {
      project: {...project, peer},
      bytes: get(project.file),
      draft: project.scenario ? decoder.decode(get(project.scenario)) : undefined,
    };
  const sample = (await getSamplesForBoard(target)).find(
    (s) => (s.manifestFile ?? s.file) === project.file && s.scenario === project.scenario,
  );
  if (!sample) throw Error("Open a sample manifest or a ZIP containing the firmware.");
  return {
    project: {...project, peer},
    bytes: await loadSample(sample),
    draft: sample.scenario ? await loadSampleScenario(sample.scenario) : undefined,
  };
}

const quote = (s: string) => JSON.stringify(s).replaceAll("\x7f", "\\u007f");

// The bridge supplies canonical specs. Check the generated document with the
// same parser used on import before offering the download.
export async function projectArchive(
  board: Board,
  title: string,
  name: string,
  bytes: Uint8Array,
  specs: string[],
  arrangement: Arrangement,
  draft: string,
  seed: string,
  fixedSysClock = false,
) {
  const file =
    /^[a-zA-Z0-9_-][\w.-]*$/.test(name) && !["scenario.ts", "mimop.toml"].includes(name)
      ? name
      : "firmware.elf";
  const lines = [
    "format_version = 1",
    "name = " + quote(title),
    "",
    "[[boards]]",
    'id = "main"',
    "type = " + quote(board),
    "firmware = " + quote(file),
  ];
  if (fixedSysClock) lines.push("fixed_sys_clock = true");
  const view=nativeBoard(board)?.view;
  if(view) lines.push('view = "board-view.json"');
  const positions = arrangement.exportPositions();
  function place(key: string) {
    const at = positions[key];
    if (at) lines.push(`position = { x = ${at.x}, y = ${at.y} }`);
  }
  place("board");
  specs.forEach((spec, i) => {
    const [head, ...fields] = spec.split(",");
    const [kind, address] = head.split("@");
    lines.push("", "[[components]]", `id = "c${i + 1}"`, "type = " + quote(kind));
    if (address) lines.push("address = " + address);
    const pins: string[] = [];
    for (const field of fields) {
      const [key, value] = field.split("=");
      if (key === "spi" || key === "i2c") lines.push("bus = " + value);
      else if (["width", "height", "x_offset", "y_offset"].includes(key)) lines.push(key + " = " + value);
      else if (key === "order" || key === "name" || key === "active") lines.push(key + " = " + quote(value));
      else pins.push(key + " = " + quote(value));
    }
    lines.push("pins = { " + pins.join(", ") + " }");
    place(spec);
  });
  const files = new Map([[file, bytes]]);
  if(view) {
    const data=encoder.encode(JSON.stringify(parseBoardView(view)));
    if(data.length>512*1024) throw Error("Board view is too large.");
    files.set("board-view.json",data);
  }
  if (draft || seed !== "0") {
    const validSeed = parseSeed(seed);
    if (validSeed === null) throw Error("Enter a valid scenario seed.");
    lines.push("", "[scenario]", 'file = "scenario.ts"', "seed = " + validSeed);
    files.set("scenario.ts", encoder.encode(draft));
  }
  const text = lines.join("\n") + "\n";
  const project = await readProject(text);
  if (project.components.some((spec, i) => spec !== specs[i])) throw Error("Could not save this wiring.");
  files.set("mimop.toml", encoder.encode(text));
  return writeZip(files);
}

/** False when the user cancels. */
export async function saveProjectFile(
  board: Board,
  title: string,
  source: NonNullable<import("./hooks/useSampleLoader").Source>,
  specs: string[],
  arrangement: Arrangement,
  draft: string,
  seed: string,
  fixedSysClock = false,
) {
  const [name, bytes] =
    source.kind === "sample"
      ? ([
          source.sample.file,
          source.bytes ?? (await loadSample(source.sample)),
        ] as const)
      : ([source.name, source.bytes] as const);
  const zip = await projectArchive(board, title, name, bytes, specs, arrangement, draft, seed, fixedSysClock);
  return saveFile(`${title === "Untitled" ? "mimop-project" : title}.zip`, "mimop project", new Blob([zip], { type: "application/zip" }));
}
