import { describe, expect, it } from "vitest";
import { stateEnvelope } from "./stateEnvelopeFixture";
import {
  encodeShareFragment,
  decodeShareFragment,
  isShareFragment,
  buildShareUrl,
  MAX_ELF_PARAM_CHARS,
  MAX_ELF_BYTES,
  MAX_SCENARIO_BYTES,
  MAX_SCENARIO_PARAM_CHARS,
  MAX_SHARE_FRAGMENT_CHARS,
  ShareLinkError,
  ShareTooLargeError,
  type SharedState,
} from "./link";
import { deflateRaw } from "./compression";
import { toBase64Url } from "./base64url";

describe("v2 state links", () => {
  it("round trips H743 state with its built-in sample", async () => {
    const board = "nucleo-h743zi2";
    const state = stateEnvelope(board);
    const link = await encodeShareFragment({ v: 2, board, state, sample: "h743-blink" });
    expect(await decodeShareFragment(link)).toMatchObject({ board, state, sample: "h743-blink" });
  });
  const randomBytes = (length: number) => {
    let seed = 1;
    return Uint8Array.from({ length }, () => { seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0; return seed >>> 24; });
  };
  it("round trips state and keeps v1 byte-for-byte", async () => {
    const bytes = stateEnvelope();
    expect(await encodeShareFragment({ v: 1, board: "pico", speed: "unlimited" })).toBe("#v=1&board=pico&speed=unlimited");
    const link = await encodeShareFragment({ v: 2, board: "pico", state: bytes, speed: 0.5 });
    expect(link).toContain("#v=2&board=pico&st=");
    expect(await decodeShareFragment(link)).toMatchObject({ v: 2, board: "pico", state: bytes, speed: 0.5 });
  });
  it("requires st in v2, ignores st in v1, and ignores adc with state", async () => {
    await expect(decodeShareFragment("#v=2&board=pico")).rejects.toThrow(/snapshot/i);
    expect((await decodeShareFragment("#v=1&board=pico&st=xyz")).ignored).toContain("st");
    const link = await encodeShareFragment({ v: 2, board: "pico", state: stateEnvelope(), adc: [{ channel: 0, millivolts: 1000 }] });
    expect(link).not.toContain("adc=");
    expect((await decodeShareFragment(`${link}&adc=0%3A1000`)).ignored).toContain("adc");
  });
  it("rejects mismatched board, corrupt state, and newer versions", async () => {
    const encoded = toBase64Url(await deflateRaw(stateEnvelope("rp-pico2")));
    await expect(decodeShareFragment(`#v=2&board=pico&st=${encoded}`)).rejects.toThrow(/board/i);
    const corrupt = toBase64Url(await deflateRaw(new Uint8Array([1, 2, 3])));
    await expect(decodeShareFragment(`#v=2&board=pico&st=${corrupt}`)).rejects.toThrow(/magic|snapshot/i);
    await expect(decodeShareFragment("#v=4&board=pico")).rejects.toThrow(/newer version/);
  });
  it("enforces raw and encoded state limits", async () => {
    await expect(encodeShareFragment({ v: 2, board: "pico", state: new Uint8Array(8 * 1024 * 1024 + 1) }))
      .rejects.toMatchObject({ field: "state", limit: "raw" });
    await expect(encodeShareFragment({ v: 2, board: "pico", state: stateEnvelope("rp-pico", 1, randomBytes(32_000)) }))
      .rejects.toMatchObject({ field: "state", limit: "encoded" });
  });
  it("rejects the fragment cap when state and ELF each fit alone", async () => {
    const state = stateEnvelope("rp-pico", 1, randomBytes(28_000));
    const elf = new Uint8Array(10_000);
    elf.set([0x7f, 0x45, 0x4c, 0x46]);
    elf.set(randomBytes(9_996), 4);
    await expect(encodeShareFragment({ v: 2, board: "pico", state, elf: { name: "demo.elf", bytes: elf } }))
      .rejects.toMatchObject({ field: "fragment", limit: "encoded" });
  });
});

const elf = new Uint8Array([0x7f, 0x45, 0x4c, 0x46, 1, 2, 3]);

describe("v3 boot settings links", () => {
  const rom = "a".repeat(64);
  it("round trips required settings while defaults remain v1", async () => {
    const link = await encodeShareFragment({ v: 3, board: "pico", mmio: "lenient", boot: "rom", rom });
    expect(link).toContain("#v=3&board=pico&mmio=lenient&boot=rom&rom=");
    expect(await decodeShareFragment(link)).toMatchObject({ v: 3, mmio: "lenient", boot: "rom", rom });
    expect(await encodeShareFragment({ v: 1, board: "pico" })).toBe("#v=1&board=pico&speed=unlimited");
    expect((await decodeShareFragment(`#v=1&board=pico&mmio=lenient&boot=rom&rom=${rom}`)).ignored).toEqual(["mmio", "boot", "rom"]);
  });
  it.each(["", "mmio=other", "boot=direct", "boot=rom", `rom=${rom}`, "boot=rom&rom=ABC", `boot=rom&rom=${rom}&rom=${rom}`, `st=abc`])("rejects invalid settings %s", async (fields) => {
    await expect(decodeShareFragment(`#v=3&board=pico&${fields}`)).rejects.toThrow();
  });
  it("keeps state links on v2", async () => {
    await expect(encodeShareFragment({ v: 3, board: "pico", state: stateEnvelope(), boot: "rom", rom })).rejects.toThrow();
    await expect(encodeShareFragment({ v: 2, board: "pico", state: stateEnvelope(), mmio: "lenient" })).rejects.toThrow();
  });
  it.each(["arduino-uno", "nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi", "blue-pill"])("rejects a ROM link for %s", async (board) => {
    await expect(decodeShareFragment(`#v=3&board=${board}&boot=rom&rom=${rom}`)).rejects.toThrow(/RP board/);
  });
});

describe("share fragment", () => {
  it("round trips Blue Pill PB1 voltage and firmware", async () => {
    const link = { v: 1 as const, board: "blue-pill" as const, sample: "bluepill-blink", adc: [{ channel: 9, millivolts: 1650 }] };
    expect(await decodeShareFragment(await encodeShareFragment(link))).toMatchObject(link);
  });
  it("round trips sorted analog inputs and accepts old links", async () => {
    const hash = await encodeShareFragment({ v: 1, board: "pico", adc: [{ channel: 2, millivolts: 3300 }, { channel: 0, millivolts: 1650 }] });
    expect(hash).toContain("adc=0%3A1650%2C2%3A3300");
    expect((await decodeShareFragment(hash)).adc).toEqual([{ channel: 0, millivolts: 1650 }, { channel: 2, millivolts: 3300 }]);
    expect((await decodeShareFragment("#v=1&board=pico")).adc).toBeUndefined();
  });
  it("round trips L476 components and the highest external ADC channel", async () => {
    const link = { v: 3 as const, board: "nucleo-l476rg" as const, sample: "l476-hello",
      components: ["24c02@0x50,scl=PB8,sda=PB9"], adc: [{ channel: 16, millivolts: 1234 }] };
    expect(await decodeShareFragment(await encodeShareFragment(link))).toMatchObject(link);
  });
  it("round trips high G071 ADC channels", async () => {
    const adc = [{ channel: 16, millivolts: 3300 }, { channel: 18, millivolts: 500 }];
    const hash = await encodeShareFragment({ v: 1, board: "nucleo-g071rb", adc });
    expect(await decodeShareFragment(hash)).toMatchObject({ board: "nucleo-g071rb", adc });
  });
  it("round trips Nucleo Arduino and morpho ADC1 channels", async () => {
    const hash = await encodeShareFragment({ v: 1, board: "nucleo-f411re", adc: [{ channel: 15, millivolts: 500 }, { channel: 11, millivolts: 3300 }] });
    expect((await decodeShareFragment(hash)).adc).toEqual([{ channel: 11, millivolts: 3300 }, { channel: 15, millivolts: 500 }]);
  });

  it.each(["", "0", "0:", ":1", "0:1,", "0:1,0:2", "32:1", "-1:1", "1.5:1", "0:-1", "0:1.5", "0:4294968", "0:1:2", Array.from({ length: 33 }, (_, n) => `${n}:1`).join(",")])("rejects invalid analog data %s", async (adc) => {
    await expect(decodeShareFragment(`#v=1&board=pico&adc=${encodeURIComponent(adc)}`)).rejects.toBeInstanceOf(ShareLinkError);
  });
  it("round trips ASCII and multibyte scenarios and keeps empty source", async () => {
    for (const scn of ["export default async function () {}", "// 日本語 🌸\nexport default async function () {}"] ) {
      const hash = await encodeShareFragment({ v: 1, board: "pico", scn });
      expect(hash).toContain("&scn=");
      expect((await decodeShareFragment(hash)).scn).toBe(scn);
      expect((await decodeShareFragment(`${hash}&future=yes&future=no`)).ignored).toEqual(["future"]);
      const oldKnown = new Set(["v", "board", "sample", "elf", "name", "speed"]);
      expect([...new URLSearchParams(hash.slice(1)).keys()].filter((key) => !oldKnown.has(key)))
        .toEqual(["scn"]);
    }
    expect((await decodeShareFragment(await encodeShareFragment({ v: 1, board: "pico", scn: "" }))).scn).toBe("");
    expect(await encodeShareFragment({ v: 1, board: "pico" })).toBe("#v=1&board=pico&speed=unlimited");
  });

  it("round trips the seed, title, clock, missing parts and the absence of components", async () => {
    const elf = { name: "a.elf", bytes: new Uint8Array([0x7f, 0x45, 0x4c, 0x46]) };
    const state: SharedState = { v: 1, board: "pico", elf, seed: "18446744073709551615", title: "My game", fixedSysClock: true, missing: ["scenario"], components: [] };
    expect(await decodeShareFragment(await encodeShareFragment(state))).toMatchObject({ ...state, ignored: [] });
    await expect(decodeShareFragment("#v=1&board=pico&seed=-1")).rejects.toThrow(/seed/);
  });

  it("enforces scenario and combined fragment limits", async () => {
    const raw = "a".repeat(MAX_SCENARIO_BYTES);
    expect((await decodeShareFragment(await encodeShareFragment({ v: 1, board: "pico", scn: raw }))).scn).toBe(raw);
    await expect(encodeShareFragment({ v: 1, board: "pico", scn: `${raw}a` })).rejects.toMatchObject({ field: "scenario", limit: "raw" });
    const bomb = toBase64Url(await deflateRaw(new TextEncoder().encode(`${raw}a`)));
    await expect(decodeShareFragment(`#v=1&board=pico&scn=${bomb}`)).rejects.toThrow(/too large/i);
    await expect(decodeShareFragment(`#v=1&board=pico&scn=${"A".repeat(MAX_SCENARIO_PARAM_CHARS + 1)}`)).rejects.toThrow(/too large/i);
    await expect(decodeShareFragment(`#v=1&board=pico&scn=x&future=${"a".repeat(MAX_SHARE_FRAGMENT_CHARS)}`)).rejects.toThrow(/fragment.*too large/i);
    let seed = 1;
    const noisy = Array.from({ length: 30000 }, () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
      return String.fromCharCode(32 + ((seed >>> 24) % 95));
    }).join("");
    await expect(encodeShareFragment({ v: 1, board: "pico", scn: noisy }))
      .rejects.toMatchObject({ field: "scenario", limit: "encoded" });
    await expect(encodeShareFragment({
      v: 1, board: "pico", elf: { name: "n".repeat(MAX_SHARE_FRAGMENT_CHARS), bytes: elf },
    })).rejects.toMatchObject({ field: "fragment", limit: "encoded" });
  });

  it("rejects duplicate known keys and corrupt scenario data", async () => {
    for (const key of ["v", "board", "sample", "elf", "name", "speed", "scn", "adc"]) {
      await expect(decodeShareFragment(`#v=1&board=pico&${key}=x&${key}=x`)).rejects.toThrow(/duplicate/i);
    }
    for (const scn of ["!", "AA", toBase64Url(await deflateRaw(new Uint8Array([0xff])))]) {
      await expect(decodeShareFragment(`#v=1&board=pico&scn=${scn}`)).rejects.toBeInstanceOf(ShareLinkError);
    }
  });
  it("round trips sample and speed, and ignores future fields", async () => {
    const hash = await encodeShareFragment({
      v: 1, board: "pico", sample: "rp2040-blink", speed: 0.5,
    });
    expect(hash).toBe("#v=1&board=pico&sample=rp2040-blink&speed=0.5");
    expect(await decodeShareFragment(`${hash}&scenario=next`)).toEqual({
      v: 1, board: "pico", sample: "rp2040-blink", speed: 0.5, ignored: ["scenario"],
    });
  });

  it("round trips embedded ELF and sanitizes its name", async () => {
    const hash = await encodeShareFragment({
      v: 1, board: "pico", elf: { name: "blink.elf", bytes: elf },
      speed: "unlimited",
    });
    expect(await decodeShareFragment(hash)).toEqual({
      v: 1, board: "pico", elf: { name: "blink.elf", bytes: elf },
      speed: "unlimited", ignored: [],
    });
    const renamed = new URLSearchParams(hash.slice(1));
    renamed.set("name", "folder/odd ?!.elf");
    expect((await decodeShareFragment(`#${renamed}`)).elf?.name)
      .toBe("odd___.elf");
    renamed.set("name", `folder\\${"a".repeat(70)} ?!.elf`);
    expect((await decodeShareFragment(`#${renamed}`)).elf?.name)
      .toBe(`${"a".repeat(60)}.elf`);
  });

  it.each([
    "#", "#board=pico", "#v=4&board=pico", "#v=abc&board=pico",
    "#v=1&board=nope", "#v=1&board=pico&sample=Bad!",
    "#v=1&board=pico&sample=x&elf=AA", "#v=1&board=pico&elf=a!",
    "#v=1&board=pico&speed=3",
  ])("rejects invalid %s", async (hash) => {
    await expect(decodeShareFragment(hash)).rejects.toBeInstanceOf(ShareLinkError);
  });

  it("explains newer versions", async () => {
    await expect(decodeShareFragment("#v=4&board=pico"))
      .rejects.toThrow(/newer version/i);
  });

  it("enforces encoded and decoded limits and ELF magic", async () => {
    await expect(decodeShareFragment(
      `#v=1&board=pico&elf=${"A".repeat(MAX_ELF_PARAM_CHARS + 1)}`,
    )).rejects.toThrow(/too large/i);
    const bomb = toBase64Url(await deflateRaw(new Uint8Array(MAX_ELF_BYTES + 1)));
    await expect(decodeShareFragment(`#v=1&board=pico&elf=${bomb}`))
      .rejects.toThrow(/too large/i);
    const badMagic = toBase64Url(await deflateRaw(new Uint8Array([1, 2, 3, 4])));
    await expect(decodeShareFragment(`#v=1&board=pico&elf=${badMagic}`))
      .rejects.toThrow(/ELF/i);
    const random = new Uint8Array(40000);
    let seed = 1;
    for (let i = 0; i < random.length; i++) {
      seed = (Math.imul(seed, 1664525) + 1013904223) | 0;
      random[i] = seed >>> 24;
    }
    await expect(encodeShareFragment({
      v: 1, board: "pico", elf: { name: "x", bytes: random },
    })).rejects.toBeInstanceOf(ShareTooLargeError);
  });

  it("accepts the decoded boundary and rejects the next byte", async () => {
    const bytes = new Uint8Array(MAX_ELF_BYTES);
    bytes.set(elf.subarray(0, 4));
    const encoded = toBase64Url(await deflateRaw(bytes));
    expect((await decodeShareFragment(`#v=1&board=pico&elf=${encoded}`))
      .elf?.bytes.length).toBe(MAX_ELF_BYTES);
    const larger = new Uint8Array(MAX_ELF_BYTES + 1);
    larger.set(elf.subarray(0, 4));
    await expect(decodeShareFragment(
      `#v=1&board=pico&elf=${toBase64Url(await deflateRaw(larger))}`,
    )).rejects.toThrow(/too large/i);
    await expect(decodeShareFragment(
      `#v=1&board=pico&elf=${"A".repeat(MAX_ELF_PARAM_CHARS)}`,
    )).rejects.not.toThrow(/too large/i);
    await expect(decodeShareFragment(
      `#v=1&board=pico&elf=${"A".repeat(MAX_ELF_PARAM_CHARS + 1)}`,
    )).rejects.toThrow(/too large/i);
  });

  it("refuses to encode an ELF the decoder would reject", async () => {
    const bytes = new Uint8Array(MAX_ELF_BYTES + 1);
    bytes.set(elf.subarray(0, 4));
    await expect(encodeShareFragment({
      v: 1, board: "pico", elf: { name: "big.elf", bytes },
    })).rejects.toBeInstanceOf(ShareTooLargeError);
  });

  it("rejects mutually exclusive sources while encoding", async () => {
    await expect(encodeShareFragment({
      v: 1, board: "pico", sample: "blink",
      elf: { name: "blink.elf", bytes: elf },
    })).rejects.toBeInstanceOf(ShareLinkError);
  });

  it("always encodes speed and rejects unknown encoder speeds", async () => {
    expect(await encodeShareFragment({ v: 1, board: "pico" }))
      .toBe("#v=1&board=pico&speed=unlimited");
    await expect(encodeShareFragment({ v: 1, board: "pico", speed: 3 }))
      .rejects.toBeInstanceOf(ShareLinkError);
  });

  it("accepts older links without speed without applying one", async () => {
    expect(await decodeShareFragment("#v=1&board=pico")).toEqual({
      v: 1, board: "pico", ignored: [],
    });
  });

  it("reports missing versions on share shaped fragments", async () => {
    expect(isShareFragment("#board=pico&sample=rp2040-blink")).toBe(true);
    await expect(decodeShareFragment("#board=pico&sample=rp2040-blink"))
      .rejects.toThrow("Missing or unsupported share link version.");
  });

  it("replaces fragments and recognizes share hashes", () => {
    expect(buildShareUrl("https://example.com/app?q=1#old", "#v=1"))
      .toBe("https://example.com/app?q=1#v=1");
    expect(isShareFragment("#other=1")).toBe(false);
    expect(isShareFragment("#v=2")).toBe(true);
  });
});

describe("component links", () => {
  const link = { v: 3, board: "nucleo-f411re", sample: "blink", components: ["24c02,scl=PB8,sda=PB9", "spi-echo,sck=PA5,mosi=PA7"] } as const;
  it("round trips ordered repeated component parameters without other settings", async () => {
    const fragment = await encodeShareFragment({ ...link, components: [...link.components] });
    expect(await decodeShareFragment(fragment)).toMatchObject({ ...link, ignored: [] });
  });
  it("bounds both encoding and decoding and prevents embedded extra lines", async () => {
    for (const components of [Array(9).fill("a"), ["a".repeat(129)], ["a\nb"], [""]]) {
      await expect(encodeShareFragment({ ...link, components })).rejects.toThrow(/component/i);
      const params = new URLSearchParams({ v: "3", board: link.board, mmio: "strict" });
      components.forEach(spec => params.append("component", spec));
      await expect(decodeShareFragment(String(params))).rejects.toThrow(/component/i);
    }
  });
});

it.each([1, 3] as const)("omits the cable from v%i firmware links", async v => {
  const firmware = { v, board: "nucleo-h743zi2", sample: "h743-eth-ping", mmio: v === 3 ? "lenient" : undefined, ethernet: true } as const;
  const link = await encodeShareFragment(firmware);
  expect(link).not.toMatch(/ethernet|cable/i);
  expect(await decodeShareFragment(link)).not.toHaveProperty("ethernet");
});

it("round trips MB1364 analog inputs through bit 31", async () => {
  const adc = [{ channel: 22, millivolts: 1000 }, { channel: 31, millivolts: 3300 }];
  const hash = await encodeShareFragment({ v: 1, board: "nucleo-h743zi2", adc });
  expect((await decodeShareFragment(hash)).adc).toEqual(adc);
});

it("shares the original layout and moves separately for reset", async () => {
  const layout = { at: {board:{x:0,y:0}}, moves: {board:{x:12,y:-2}} };
  const fragment = await encodeShareFragment({v:1,board:"pico",layout});
  expect((await decodeShareFragment(fragment)).layout).toEqual(layout);
  await expect(decodeShareFragment("v=1&board=pico&layout=%7B%7D")).rejects.toThrow();
});
