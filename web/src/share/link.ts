import { BOARDS } from "../boards";
import type { Board } from "../wasm";
import type { SpeedTarget } from "../worker/protocol";
import { isAllowedSpeed, SPEED_VALUES } from "../speed";
import { fromBase64Url, toBase64Url } from "./base64url";
import { deflateRaw, inflateRaw } from "./compression";

export const MAX_ELF_PARAM_CHARS = 32 * 1024;
export const MAX_ELF_BYTES = 1024 * 1024;

export interface SharedState {
  v: 1;
  board: Board;
  sample?: string;
  elf?: { name: string; bytes: Uint8Array };
  speed?: SpeedTarget;
  ignored?: string[];
}

export class ShareLinkError extends Error {
  name = "ShareLinkError";
}

export class ShareTooLargeError extends ShareLinkError {
  name = "ShareTooLargeError";
  readonly sizeBytes: number;
  readonly limit: "raw" | "encoded";
  constructor(sizeBytes: number, limit: "raw" | "encoded") {
    super("Firmware is too large to embed in a link.");
    this.sizeBytes = sizeBytes;
    this.limit = limit;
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
  params.set("speed", String(speed));
  return `#${params}`;
}

export function isShareFragment(hash: string): boolean {
  const params = new URLSearchParams(hash.replace(/^#/, ""));
  return ["v", "board", "sample", "elf"].some((key) => params.has(key));
}

export async function decodeShareFragment(hash: string): Promise<SharedState> {
  const params = new URLSearchParams(hash.replace(/^#/, ""));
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
  const known = new Set(["v", "board", "sample", "elf", "name", "speed"]);
  const state: SharedState = { v: 1, board, ignored: [...new Set([...params.keys()].filter((key) => !known.has(key)))] };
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

export function buildShareUrl(base: string, fragment: string): string {
  return `${base.split("#", 1)[0]}${fragment}`;
}
