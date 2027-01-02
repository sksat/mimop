import { componentFlags, MAX_BUS_COMPONENTS, MAX_CONTROLS, MAX_SPEC_LENGTH, validComponentSpecs } from "../connected/specs.ts";
import type { Board } from "../wasm";

export type MmioPolicy = "strict" | "lenient";
export interface RomInfo { soc: "rp2040" | "rp2350"; sha256: string; known: string | null; version: number; stepping: string }
export interface BootConfig { controlPins?: Record<string,number>; mmio: MmioPolicy; bootRom: RomInfo | null; components: string[]; fixedSysClock?: boolean }
export type LiveBoot = ({ mode: "direct" } | ({ mode: "rom-flash" } & RomInfo)) & { mmio: MmioPolicy; components?: string[] };
export interface StateRequirements { board: string; bootRomSha256: string | null; bootRomKnown: string | null; variant: string | null }

export function firmwareLoadError(name: string, reason: string, bootRomConfigured: boolean): string {
  const message = `Could not load ${name}: ${reason.replace(/\.+$/, "")}.`;
  return bootRomConfigured && reason.includes("rom-flash requires a flash-range payload")
    ? `${message} Boot ROM → flash needs a flash image (e.g. a pico-sdk build linked for flash); switch Boot mode to Direct ELF for RAM-only ELFs.`
    : message;
}

export function boardSoc(board: Board): RomInfo["soc"] | null {
  if (board === "pico" || board === "xiao-rp2040") return "rp2040";
  if (board === "pico2" || board === "xiao-rp2350") return "rp2350";
  return null;
}
export function parseRomInfo(value: unknown): RomInfo {
  if (!value || typeof value !== "object") throw new Error("Invalid boot ROM information.");
  const v = value as Record<string, unknown>;
  if ((v.soc !== "rp2040" && v.soc !== "rp2350") || typeof v.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(v.sha256) || (v.known !== null && typeof v.known !== "string") || !Number.isInteger(v.version) || typeof v.stepping !== "string") throw new Error("Invalid boot ROM information.");
  return v as unknown as RomInfo;
}
export function parseBootConfig(json: string): BootConfig {
  const value: unknown = JSON.parse(json);
  if (!value || typeof value !== "object") throw new Error("Invalid boot configuration.");
  const v = value as Record<string, unknown>;
  if (v.mmio !== "strict" && v.mmio !== "lenient") throw new Error("Invalid MMIO policy.");
  const { components = [] } = v;
  if (!validComponentSpecs(components)) throw new Error("Invalid configured components.");
  return { ...(v.controlPins ? {controlPins:v.controlPins as Record<string,number>} : {}), ...(v.fixedSysClock === true ? {fixedSysClock: true} : {}), components, mmio: v.mmio, bootRom: v.bootRom === null ? null : parseRomInfo(v.bootRom) };
}
export function parseLiveBoot(json: string, mmio: string): LiveBoot {
  const value: unknown = JSON.parse(json);
  if (!value || typeof value !== "object" || (mmio !== "strict" && mmio !== "lenient")) throw new Error("Invalid live boot configuration.");
  const v = value as Record<string, unknown>;
  if (v.mode === "direct") return { mode: "direct", mmio };
  if (v.mode === "rom-flash") return { mode: "rom-flash", ...parseRomInfo(v), mmio };
  throw new Error("Invalid live boot mode.");
}
export function parseStateRequirements(json: string): StateRequirements {
  const value: unknown = JSON.parse(json);
  if (!value || typeof value !== "object") throw new Error("Invalid state requirements.");
  const v = value as Record<string, unknown>;
  if (typeof v.board !== "string" || (v.bootRomSha256 !== null && (typeof v.bootRomSha256 !== "string" || !/^[0-9a-f]{64}$/.test(v.bootRomSha256))) || (v.bootRomKnown !== null && typeof v.bootRomKnown !== "string") || (v.variant !== null && typeof v.variant !== "string")) throw new Error("Invalid state requirements.");
  return v as unknown as StateRequirements;
}
export function replayFlags(live?: LiveBoot | null): string {
  return `${live?.mmio === "lenient" ? " --mmio lenient" : ""}${live?.mode === "rom-flash" ? ` --boot rom-flash --bootrom <bootrom.bin> --revision ${live.stepping}` : ""}${componentFlags(live?.components ?? [])}`;
}

export interface BootLinkSettings { components?: string[]; mmio?: MmioPolicy; boot?: "rom"; rom?: string }
export function validateV3BootSettings(settings: BootLinkSettings): void {
  const components = settings.components ?? [];
  if (!validComponentSpecs(components)) throw new Error(`Invalid components in shared link (up to ${MAX_BUS_COMPONENTS} bus components and ${MAX_CONTROLS} controls of ${MAX_SPEC_LENGTH} characters each).`);
  if (!components.length && settings.mmio === undefined && settings.boot === undefined) throw new Error("A v3 link requires boot or MMIO settings or components.");
  if (settings.mmio !== undefined && settings.mmio !== "strict" && settings.mmio !== "lenient") throw new Error("Invalid MMIO policy in shared link.");
  if (settings.boot !== undefined && settings.boot !== "rom") throw new Error("Invalid boot mode in shared link.");
  if ((settings.boot === "rom") !== (settings.rom !== undefined) || (settings.rom !== undefined && !/^[0-9a-f]{64}$/.test(settings.rom))) throw new Error("Invalid boot ROM SHA-256 in shared link.");
}
export function decodeV3BootParams(params: URLSearchParams, board: Board): BootLinkSettings {
  const settings: BootLinkSettings = {};
  if (params.has("component")) settings.components = params.getAll("component");
  const mmio = params.get("mmio");
  const boot = params.get("boot");
  const rom = params.get("rom");
  if (mmio !== null) settings.mmio = mmio as MmioPolicy;
  if (boot !== null) settings.boot = boot as "rom";
  if (rom !== null) settings.rom = rom;
  validateV3BootSettings(settings);
  if (settings.boot === "rom" && boardSoc(board) === null) throw new Error("Boot ROM links require an RP board.");
  return settings;
}
export function encodeV3BootParams(settings: BootLinkSettings, params: URLSearchParams): void {
  validateV3BootSettings(settings);
  for (const spec of settings.components ?? []) params.append("component", spec);
  if (settings.mmio) params.set("mmio", settings.mmio);
  if (settings.boot) { params.set("boot", settings.boot); params.set("rom", settings.rom!); }
}
