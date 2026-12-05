import { BOARDS } from "../boards";
import type { Board } from "../wasm";
import type { SpeedTarget } from "../worker/protocol";
import { isAllowedSpeed, SPEED_VALUES } from "../speed";
import { fromBase64Url, toBase64Url } from "./base64url";
import { deflateRaw, inflateRaw } from "./compression";

export const MAX_ELF_PARAM_CHARS = 32 * 1024;
export const MAX_ELF_BYTES = 1024 * 1024;
export const MAX_SCENARIO_PARAM_CHARS = 16 * 1024;
export const MAX_SCENARIO_BYTES = 64 * 1024;
export const MAX_SHARE_FRAGMENT_CHARS = 48 * 1024;

export interface SharedState {
  v: 1;
  board: Board;
  sample?: string;
  elf?: { name: string; bytes: Uint8Array };
  speed?: SpeedTarget;
  scn?: string;
  adc?: Array<{ channel: number; millivolts: number }>;
  ignored?: string[];
}

export class ShareLinkError extends Error {
  name = "ShareLinkError";
}

export class ShareTooLargeError extends ShareLinkError {
  name = "ShareTooLargeError";
  readonly sizeBytes: number;
  readonly limit: "raw" | "encoded";
  readonly field: "firmware" | "scenario" | "fragment";
  constructor(sizeBytes: number, limit: "raw" | "encoded", field: "firmware" | "scenario" | "fragment" = "firmware") {
    super(`${field === "fragment" ? "Share fragment" : field === "scenario" ? "Scenario" : "Firmware"} is too large to embed in a link.`);
    this.sizeBytes = sizeBytes;
    this.limit = limit;
    this.field = field;
  }
}

export async function encodeShareFragment(state: SharedState): Promise<string> {
  if (state.sample && state.elf) {
    throw new ShareLinkError("A link cannot contain both a sample and firmware.");
  }
  const speed = state.speed ?? "unlimited";
  if (!isAllowedSpeed(speed)) throw new ShareLinkError("Invalid speed in shared link.");
  const params = new URLSearchParams({ v: "1", board: state.board });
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
  if (state.scn) {
    const bytes = new TextEncoder().encode(state.scn);
    if (bytes.length > MAX_SCENARIO_BYTES) throw new ShareTooLargeError(bytes.length, "raw", "scenario");
    const encoded = toBase64Url(await deflateRaw(bytes));
    if (encoded.length > MAX_SCENARIO_PARAM_CHARS) throw new ShareTooLargeError(encoded.length, "encoded", "scenario");
    params.set("scn", encoded);
  }
  if (state.adc?.length) {
    validateAdc(state.adc);
    params.set("adc", [...state.adc].sort((a, b) => a.channel - b.channel).map(({ channel, millivolts }) => `${channel}:${millivolts}`).join(","));
  }
  params.set("speed", String(speed));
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
  const known = new Set(["v", "board", "sample", "elf", "name", "speed", "scn", "adc"]);
  for (const key of known) {
    if (params.getAll(key).length > 1) throw new ShareLinkError(`Duplicate ${key} in shared link.`);
  }
  const version = params.get("v");
  if (version !== "1") {
    if (version && /^\d+$/.test(version) && Number(version) > 1) {
      throw new ShareLinkError("This link was made by a newer version of essiun.");
    }
    throw new ShareLinkError("Missing or unsupported share link version.");
  }

  const boardValue = params.get("board");
  if (!BOARDS.some((entry) => entry.id === boardValue)) {
    throw new ShareLinkError("Unknown board in shared link.");
  }
  const board = boardValue as Board;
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
  const state: SharedState = { v: 1, board, ignored: [...new Set([...params.keys()].filter((key) => !known.has(key)))] };
  const adcText = params.get("adc");
  if (adcText !== null) {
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
