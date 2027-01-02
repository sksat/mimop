import { parseBoardView } from "@sksat/mimop-component-view";
import { nativeBoard, registeredBoard } from "../nativeBoard";
import { decodeLayout, type Layout } from "../workbench/arrangement";
import { BOARDS } from "../boards";
import type { Board } from "../wasm";
import type { SpeedTarget } from "../session/protocol";
import { parseSeed } from "../scenario/options";
import { isAllowedSpeed, SPEED_VALUES } from "../speed";
import { fromBase64Url, toBase64Url } from "./base64url";
import { deflateRaw, inflateRaw } from "./compression";
import { peekStateEnvelope } from "./stateEnvelope";
import { decodeV3BootParams, encodeV3BootParams, validateV3BootSettings, type BootLinkSettings } from "../boot/bootConfig";

export const MAX_ELF_PARAM_CHARS = 32 * 1024;
export const MAX_ELF_BYTES = 1024 * 1024;
export const MAX_SCENARIO_PARAM_CHARS = 16 * 1024;
export const MAX_SCENARIO_BYTES = 64 * 1024;
export const MAX_SHARE_FRAGMENT_CHARS = 48 * 1024;
export const MAX_STATE_PARAM_CHARS = 40 * 1024;
export const MAX_STATE_BYTES = 8 * 1024 * 1024;

export interface SharedState extends BootLinkSettings {
  v: 1 | 2 | 3;
  board: Board;
  layout?: Layout;
  state?: Uint8Array;
  sample?: string;
  elf?: { name: string; bytes: Uint8Array };
  speed?: SpeedTarget;
  scn?: string;
  adc?: Array<{ channel: number; millivolts: number }>;
  seed?: string;
  title?: string;
  /** For embedded firmware. A sample brings its own setting. */
  fixedSysClock?: boolean;
  /** Parts that did not fit: the name of the firmware, or "scenario". */
  missing?: string[];
  ignored?: string[];
}

export class ShareLinkError extends Error {
  name = "ShareLinkError";
}

export class ShareTooLargeError extends ShareLinkError {
  name = "ShareTooLargeError";
  readonly sizeBytes: number;
  readonly limit: "raw" | "encoded";
  readonly field: "firmware" | "scenario" | "fragment" | "state";
  constructor(sizeBytes: number, limit: "raw" | "encoded", field: "firmware" | "scenario" | "fragment" | "state" = "firmware") {
    super(`${field === "fragment" ? "Share fragment" : field === "scenario" ? "Scenario" : field === "state" ? "Snapshot" : "Firmware"} is too large to embed in a link.`);
    this.sizeBytes = sizeBytes;
    this.limit = limit;
    this.field = field;
  }
}

export async function encodeShareFragment(state: SharedState): Promise<string> {
  if (state.v === 2 && !state.state) throw new ShareLinkError("A v2 link requires a snapshot.");
  if (state.v !== 2 && state.state) throw new ShareLinkError("Only a v2 link can contain a snapshot.");
  if (state.v === 2 && (state.mmio || state.boot || state.rom || state.components)) throw new ShareLinkError("Snapshot links carry their own boot settings.");
  if (state.v === 3) { try { validateV3BootSettings(state); } catch (error) { throw new ShareLinkError(error instanceof Error ? error.message : String(error)); } }
  if (state.sample && state.elf) {
    throw new ShareLinkError("A link cannot contain both a sample and firmware.");
  }
  const speed = state.speed ?? "unlimited";
  if (!isAllowedSpeed(speed)) throw new ShareLinkError("Invalid speed in shared link.");
  const params = new URLSearchParams({ v: String(state.v), board: state.board });
  if (state.layout) params.set("layout", JSON.stringify(state.layout));
  if (state.v === 3) {
    encodeV3BootParams(state, params);
  }
  if (state.components?.length === 0) params.set("components", "none");
  if (state.state) {
    if (state.state.length > MAX_STATE_BYTES) throw new ShareTooLargeError(state.state.length, "raw", "state");
    const header = peekStateEnvelope(state.state);
    if (header.codec !== 1) throw new ShareLinkError("Snapshot links require codec 1.");
    if (header.board !== state.board) throw new ShareLinkError("Snapshot board does not match the link board.");
    if (header.decompressedLen > MAX_STATE_BYTES) throw new ShareTooLargeError(header.decompressedLen, "raw", "state");
    const encoded = toBase64Url(await deflateRaw(state.state));
    if (encoded.length > MAX_STATE_PARAM_CHARS) throw new ShareTooLargeError(encoded.length, "encoded", "state");
    params.set("st", encoded);
  }
  if (state.sample) params.set("sample", state.sample);
  if (state.elf) {
    // Highly compressible images can fit the parameter limit yet exceed
    // the decoder's bomb guard, which would yield a link nobody can open.
    if (state.elf.bytes.length > MAX_ELF_BYTES) {
      throw new ShareTooLargeError(state.elf.bytes.length, "raw");
    }
    const encoded = toBase64Url(await deflateRaw(state.elf.bytes));
    if (encoded.length > MAX_ELF_PARAM_CHARS) {
      throw new ShareTooLargeError(encoded.length, "encoded");
    }
    params.set("elf", encoded);
    params.set("name", state.elf.name);
  }
  if (state.scn !== undefined) {
    const bytes = new TextEncoder().encode(state.scn);
    if (bytes.length > MAX_SCENARIO_BYTES) throw new ShareTooLargeError(bytes.length, "raw", "scenario");
    const encoded = toBase64Url(await deflateRaw(bytes));
    if (encoded.length > MAX_SCENARIO_PARAM_CHARS) throw new ShareTooLargeError(encoded.length, "encoded", "scenario");
    params.set("scn", encoded);
  }
  if (!state.state && state.adc?.length) {
    validateAdc(state.adc);
    params.set("adc", [...state.adc].sort((a, b) => a.channel - b.channel).map(({ channel, millivolts }) => `${channel}:${millivolts}`).join(","));
  }
  params.set("speed", String(speed));
  if (state.seed) params.set("seed", state.seed);
  if (state.title) params.set("title", state.title);
  if (state.elf && state.fixedSysClock) params.set("clock", "fixed");
  for (const part of state.missing ?? []) params.append("missing", part);
  const view=nativeBoard(state.board)?.view;
  if(view){
    params.set("view",JSON.stringify(parseBoardView(view)));
    if(params.toString().length+1>MAX_SHARE_FRAGMENT_CHARS) params.delete("view");
  }
  const fragment = `#${params}`;
  if (fragment.length > MAX_SHARE_FRAGMENT_CHARS) throw new ShareTooLargeError(fragment.length, "encoded", "fragment");
  return fragment;
}

export function isShareFragment(hash: string): boolean {
  const params = new URLSearchParams(hash.replace(/^#/, ""));
  return ["v", "board", "sample", "elf"].some((key) => params.has(key));
}

export async function decodeShareFragment(hash: string): Promise<SharedState> {
  if (hash.length > MAX_SHARE_FRAGMENT_CHARS) throw new ShareLinkError("Share fragment is too large.");
  const params = new URLSearchParams(hash.replace(/^#/, ""));
  const version = params.get("v");
  const known = new Set(["v","view", "layout", "board", "sample", "elf", "name", "speed", "scn", "adc", "seed", "title", "clock", "missing", "components", ...(version === "2" ? ["st"] : []), ...(version === "3" ? ["mmio", "boot", "rom", "component"] : [])]);
  for (const key of known) {
    if (key !== "component" && key !== "missing" && params.getAll(key).length > 1) throw new ShareLinkError(`Duplicate ${key} in shared link.`);
  }
  if (version !== "1" && version !== "2" && version !== "3") {
    if (version && /^\d+$/.test(version) && Number(version) > 3) {
      throw new ShareLinkError("This link was made by a newer version of mimop.");
    }
    throw new ShareLinkError("Missing or unsupported share link version.");
  }

  const boardValue = params.get("board");
  if (!registeredBoard(boardValue) && !BOARDS.some((entry) => entry.id === boardValue)) {
    throw new ShareLinkError("Unknown board " + boardValue + ". Connect its native runner.");
  }
  const board = boardValue as Board;
  if(params.has("view")) parseBoardView(JSON.parse(params.get("view")!));
  const sample = params.get("sample");
  const elfText = params.get("elf");
  if (sample !== null && !/^[a-z0-9-]+$/.test(sample)) {
    throw new ShareLinkError("Invalid sample id in shared link.");
  }
  if (sample !== null && elfText !== null) {
    throw new ShareLinkError("A link cannot contain both a sample and firmware.");
  }

  // Unknown fields are reported rather than rejected so that later fields
  // (such as a scenario) keep v1 links openable on older builds.
  const state: SharedState = { v: version === "2" ? 2 : version === "3" ? 3 : 1, board, ignored: [...new Set([...params.keys()].filter((key) => !known.has(key) || (version === "2" && key === "adc")))] };
  if (params.has("layout")) state.layout = decodeLayout(params.get("layout")!);
  if (version === "3") {
    if (params.has("st")) throw new ShareLinkError("Snapshot links must use v2.");
    try { Object.assign(state, decodeV3BootParams(params, board)); }
    catch (error) { throw new ShareLinkError(error instanceof Error ? error.message : String(error)); }
  }
  if (version === "2") {
    const encoded = params.get("st");
    if (!encoded) throw new ShareLinkError("A v2 link requires a snapshot.");
    if (encoded.length > MAX_STATE_PARAM_CHARS) throw new ShareLinkError("Embedded snapshot is too large.");
    try {
      const bytes = await inflateRaw(fromBase64Url(encoded), MAX_STATE_BYTES, "state");
      const header = peekStateEnvelope(bytes);
      if (header.codec !== 1) throw new ShareLinkError("Snapshot links require codec 1.");
      if (header.board !== board) throw new ShareLinkError("Snapshot board does not match the link board.");
      if (header.decompressedLen > MAX_STATE_BYTES) throw new ShareLinkError("Embedded snapshot is too large.");
      state.state = bytes;
    } catch (error) {
      throw new ShareLinkError(error instanceof Error ? error.message : "Invalid embedded snapshot.");
    }
  }
  const adcText = params.get("adc");
  if (adcText !== null && version !== "2") {
    const entries = adcText.split(",");
    if (entries.length > 32) throw new ShareLinkError("Too many analog inputs in shared link.");
    const adc = entries.map((entry) => {
      if (!/^(0|[1-9]\d*):(0|[1-9]\d*)$/.test(entry)) throw new ShareLinkError("Invalid analog input in shared link.");
      const [channel, millivolts] = entry.split(":").map(Number);
      return { channel, millivolts };
    });
    validateAdc(adc);
    state.adc = adc;
  }
  const scenarioText = params.get("scn");
  if (scenarioText !== null) {
    if (scenarioText.length > MAX_SCENARIO_PARAM_CHARS) throw new ShareLinkError("Embedded scenario is too large.");
    try {
      const bytes = await inflateRaw(fromBase64Url(scenarioText), MAX_SCENARIO_BYTES, "scenario");
      state.scn = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch (error) {
      throw new ShareLinkError(error instanceof Error ? error.message : "Invalid embedded scenario.");
    }
  }
  if (sample !== null) state.sample = sample;
  if (elfText !== null) {
    if (elfText.length > MAX_ELF_PARAM_CHARS) {
      throw new ShareLinkError("Embedded firmware is too large.");
    }
    let bytes: Uint8Array;
    try {
      bytes = await inflateRaw(fromBase64Url(elfText), MAX_ELF_BYTES);
    } catch (error) {
      throw new ShareLinkError(
        error instanceof Error ? error.message : "Invalid embedded firmware.",
      );
    }
    if (bytes.length < 4 || bytes[0] !== 0x7f || bytes[1] !== 0x45 ||
      bytes[2] !== 0x4c || bytes[3] !== 0x46) {
      throw new ShareLinkError("Embedded firmware is not an ELF file.");
    }
    const rawName = params.get("name")?.split(/[\\/]/).pop() || "shared.elf";
    const safeName = rawName.replace(/[^A-Za-z0-9._-]/g, "_");
    const extension = safeName.endsWith(".elf") ? ".elf" : "";
    state.elf = {
      name: (extension ? safeName.slice(0, -extension.length).slice(0, 64 - extension.length) + extension : safeName.slice(0, 64)) || "shared.elf",
      bytes,
    };
  }

  const seed = params.get("seed");
  if (seed !== null) {
    if (parseSeed(seed) === null) throw new ShareLinkError("Invalid scenario seed in shared link.");
    state.seed = seed;
  }
  const title = params.get("title")?.trim().slice(0, 100);
  if (title) state.title = title;
  if (params.get("components") === "none") state.components = [];
  if (params.get("clock") === "fixed") state.fixedSysClock = true;
  const missing = params.getAll("missing").slice(0, 2).map(part => part.slice(0, 100));
  if (missing.length) state.missing = missing;

  const speed = params.get("speed");
  if (speed !== null) {
    if (!SPEED_VALUES.some((value) => String(value) === speed)) {
      throw new ShareLinkError("Invalid speed in shared link.");
    }
    state.speed = speed === "unlimited" ? "unlimited" : Number(speed);
  }
  return state;
}

function validateAdc(adc: SharedState["adc"]): void {
  if (!adc || adc.length > 32) throw new ShareLinkError("Too many analog inputs in shared link.");
  const seen = new Set<number>();
  for (const { channel, millivolts } of adc) {
    if (!Number.isInteger(channel) || channel < 0 || channel > 31 || seen.has(channel) ||
      !Number.isInteger(millivolts) || millivolts < 0 || millivolts > 4294967) {
      throw new ShareLinkError("Invalid analog input in shared link.");
    }
    seen.add(channel);
  }
}

export function buildShareUrl(base: string, fragment: string): string {
  return `${base.split("#", 1)[0]}${fragment}`;
}
