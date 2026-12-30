import { describe, expect, it } from "vitest";
import { boardSoc, decodeV3BootParams, encodeV3BootParams, firmwareLoadError, parseBootConfig, parseLiveBoot, parseRomInfo, parseStateRequirements, replayFlags } from "./bootConfig";

const rom = { soc: "rp2040" as const, sha256: "a".repeat(64), known: null, version: 3, stepping: "B2" };
describe("boot configuration boundary", () => {
  it("explains flash-only boot failures without changing unrelated load errors", () => {
    const reason = 'ParseError("rom-flash requires a flash-range payload")';
    expect(firmwareLoadError("ram.elf", reason, true)).toContain("switch Boot mode to Direct ELF for RAM-only ELFs");
    expect(firmwareLoadError("ram.elf", reason, false)).toBe(`Could not load ram.elf: ${reason}.`);
    expect(firmwareLoadError("bad.elf", "invalid ELF.", true)).toBe("Could not load bad.elf: invalid ELF.");
  });
  it("maps both variants of each RP board to its SoC", () => {
    expect(boardSoc("pico")).toBe("rp2040");
    expect(boardSoc("xiao-rp2040")).toBe("rp2040");
    expect(boardSoc("pico2")).toBe("rp2350");
    expect(boardSoc("xiao-rp2350")).toBe("rp2350");
    expect(boardSoc("arduino-uno")).toBeNull();
  });
  it("validates config, live board, and state requirement JSON", () => {
    expect(parseBootConfig(JSON.stringify({ mmio: "lenient", bootRom: rom })).bootRom?.sha256).toBe(rom.sha256);
    expect(parseLiveBoot(JSON.stringify({ mode: "rom-flash", ...rom }), "lenient")).toMatchObject({ mode: "rom-flash", stepping: "B2" });
    expect(parseStateRequirements(JSON.stringify({ board: "pico", bootRomSha256: rom.sha256, bootRomKnown: null, variant: "rom-flash" })).bootRomSha256).toBe(rom.sha256);
    expect(() => parseBootConfig('{')).toThrow();
    expect(() => parseBootConfig('{"mmio":"other","bootRom":null}')).toThrow();
    expect(() => parseLiveBoot('{"mode":"future"}', "strict")).toThrow();
    expect(() => parseRomInfo({ ...rom, sha256: "ABC" })).toThrow();
    expect(() => parseStateRequirements('{"board":"pico","bootRomSha256":"bad","bootRomKnown":null,"variant":null}')).toThrow();
  });
  it("builds replay flags only for active settings", () => {
    expect(replayFlags({ mode: "direct", mmio: "strict" })).toBe("");
    expect(replayFlags({ mode: "rom-flash", mmio: "lenient", ...rom, stepping: "B0" } as const)).toBe(" --mmio lenient --boot rom-flash --bootrom <bootrom.bin> --revision B0");
    expect(replayFlags({ mode: "rom-flash", mmio: "strict", ...rom, soc: "rp2350", stepping: "A3" } as const)).toContain("--revision A3");
  });
  it("round trips and validates v3 link parameters", () => {
    const params = new URLSearchParams();
    encodeV3BootParams({ mmio: "lenient", boot: "rom", rom: rom.sha256 }, params);
    expect(decodeV3BootParams(params, "pico")).toEqual({ mmio: "lenient", boot: "rom", rom: rom.sha256 });
    expect(() => decodeV3BootParams(new URLSearchParams("boot=rom&rom=ABC"), "pico")).toThrow();
    expect(() => decodeV3BootParams(params, "arduino-uno")).toThrow(/RP board/);
    expect(() => decodeV3BootParams(params, "nucleo-f411re")).toThrow(/RP board/);
  });
});

it("parses configured components and includes them in replay commands", () => {
  const config = { mmio: "strict", bootRom: null, components: ["24c02,scl=PB8,sda=PB9"] };
  expect(parseBootConfig(JSON.stringify(config))).toEqual(config);
  expect(() => parseBootConfig(JSON.stringify({ ...config, components: [1] }))).toThrow();
  expect(() => parseBootConfig(JSON.stringify({ ...config, components: ["x".repeat(129)] }))).toThrow();
  expect(replayFlags({ mode: "direct", mmio: "strict", components: config.components })).toBe(" --component '24c02,scl=PB8,sda=PB9'");
});
