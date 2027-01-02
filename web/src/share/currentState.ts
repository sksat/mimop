import type { BootConfig, LiveBoot } from "../boot/bootConfig";
import type { FirmwareSource } from "../hooks/useShareLink";
import { isSampleProject } from "../samples";
import type { SpeedTarget } from "../session/protocol";
import type { Board } from "../wasm";
import type { Arrangement } from "../workbench/arrangement";
import { encodeShareFragment, ShareTooLargeError, type SharedState } from "./link";

/** What a link says about the project on the screen. */
export interface ProjectState {
  board: Board;
  title?: string;
  source: FirmwareSource;
  loaded: boolean;
  fileName: string | null;
  arrangement?: Arrangement;
  targetSpeed: SpeedTarget;
  /** Left out of the link when undefined. */
  scenario?: string;
  seed?: string;
  analog?: ReadonlyMap<number, number>;
  liveBoot?: LiveBoot;
  bootConfig?: BootConfig;
  /** What the link that opened this project named without holding it. */
  missing?: string[];
}

export function shareState(project: ProjectState, withFirmware = true): SharedState {
  const { board, loaded, fileName, liveBoot, bootConfig, scenario, analog, seed, title } = project;
  const source = withFirmware && loaded ? project.source : null;
  const sample = source?.kind === "sample" && source.sample.file === fileName ? source.sample : undefined;
  const state: SharedState = { v: 1, board, speed: project.targetSpeed };
  const layout = project.arrangement?.save();
  if (layout) state.layout = layout;
  const mmio = loaded ? liveBoot?.mmio : bootConfig?.mmio;
  const rom = loaded ? (liveBoot?.mode === "rom-flash" ? liveBoot : null) : bootConfig?.bootRom;
  const components = bootConfig?.components ?? liveBoot?.components;
  if (mmio === "lenient" || rom || components?.length) {
    if (components?.length) state.components = components;
    state.v = 3;
    if (mmio === "lenient") state.mmio = "lenient";
    if (rom) { state.boot = "rom"; state.rom = rom.sha256; }
  }
  // Without these, the sample would bring its own again.
  if (sample?.components?.length && !components?.length) state.components = [];
  if (scenario || (sample?.scenario && scenario !== undefined)) state.scn = scenario;
  if (seed && (seed !== "0" || sample?.seed)) state.seed = seed;
  if (title && title !== "Untitled" && !(sample && isSampleProject(sample) && sample.title === title)) state.title = title;
  const missing = project.missing?.filter(part => part === "scenario" ? !scenario : !loaded);
  if (missing?.length) state.missing = missing;
  if (sample) state.sample = sample.id;
  if (source?.kind === "file" && source.name === fileName) {
    state.elf = { name: source.name, bytes: source.bytes };
    if (bootConfig?.fixedSysClock) state.fixedSysClock = true;
  }
  if ((state.sample || state.elf) && analog?.size) state.adc = [...analog].map(([channel, millivolts]) => ({ channel, millivolts }));
  return state;
}

const unfit = new WeakSet<Uint8Array>();

/** The fragment for the address bar. It names the parts that do not fit instead of holding them. */
export async function addressFragment(state: SharedState): Promise<string> {
  state = { ...state, missing: [...state.missing ?? []] };
  const leaveOut = (part: "elf" | "scn") => {
    state.missing!.push(part === "elf" ? state.elf!.name : "scenario");
    delete state[part];
  };
  if (state.elf && unfit.has(state.elf.bytes)) leaveOut("elf");
  for (;;) {
    try { return await encodeShareFragment(state); }
    catch (error) {
      if (!(error instanceof ShareTooLargeError)) throw error;
      if (state.elf && error.field !== "scenario") {
        if (error.field === "firmware") unfit.add(state.elf.bytes);
        leaveOut("elf");
      } else if (state.scn) leaveOut("scn");
      else throw error;
    }
  }
}
