import type { Sample } from "./samples";
import { beforeEach, describe, expect, it, vi } from "vitest";

const sample: Sample = {
  id: "blink",
  boards: ["pico"],
  title: "Blink",
  description: "Toggles LED",
  file: "blink.elf",
  size: 2,
  sha256: "f".repeat(64),
  license: "MPL-2.0",
  source: ["blink.s"],
};

describe("samples", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    vi.resetModules();
  });
  it("loads only projects matching the board and distribution file", async () => {
    const entry = { ...sample, file: "rp2040-blink.elf", projects: ["rp2040-blink/pico/mimop.toml"] };
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue({
      ok: true, json: async () => ({ version: 1, samples: [entry, {...entry,file:"other.elf"}, {...entry,license:" "}, {...entry,projects:["../bad"]}] }),
    }));
    const { getSamplesForBoard } = await import("./samples");
    expect(await getSamplesForBoard("pico")).toMatchObject([{title:"Blink GPIO25"}]);
    expect(await getSamplesForBoard("arduino-uno")).toEqual([]);
    expect(fetch).toHaveBeenCalledTimes(1);
  });
  it("reads the console arrangement and rejects escaping paths", async () => {
    const { readProject } = await import("./samples");
    const {default:text} = await import("../samples/dma-cpu-gamepico/mimop.toml?raw");
    const project = await readProject(text);
    expect(project.components.map(spec=>project.at[spec].x)).toEqual([0,-250,250]);
    await expect(readProject(text.replace("dma-cpu-gamepico.elf","../game.elf"))).rejects.toThrow();
  });
  it("exposes manifest failures and retries the next request", async () => {
    vi.stubGlobal("fetch", vi.fn()
      .mockRejectedValueOnce(Error("offline"))
      .mockResolvedValueOnce({
        ok: true,
        json: async () => ({ version: 1, samples: [] }),
      }));
    const { getSamplesForBoard } = await import("./samples");
    await expect(getSamplesForBoard("pico")).rejects.toThrow("offline");
    expect(await getSamplesForBoard("pico")).toEqual([]);
  });
  it("has the browser check the ELF digest", async () => {
    const fetch = vi.fn().mockResolvedValue({ ok: true, arrayBuffer: async () => new Uint8Array([1, 2]).buffer });
    vi.stubGlobal("fetch", fetch);
    const { loadSample } = await import("./samples");
    expect(await loadSample(sample)).toEqual(new Uint8Array([1, 2]));
    expect(fetch).toHaveBeenCalledWith(expect.stringMatching(/blink\.elf$/), {
      integrity: `sha256-${"/".repeat(42)}8=`,
    });
    fetch.mockRejectedValue(new TypeError("Failed to fetch"));
    await expect(loadSample(sample)).rejects.toThrow(/differs from the sample list/);
  });
});

vi.mock("./session/worker", async () => {
  const { parse_project } = await import("../bindings/pkg-node/mimop_wasm");
  return { readProjectFile: async (source: string) => parse_project(source) };
});

it("classifies parsed projects by wiring or scenario, including the shared press fixture", async () => {
  vi.resetModules();
  const { isSampleProject, readProject } = await import("./samples");
  expect(isSampleProject({ components: [] })).toBe(false);
  expect(isSampleProject({ scenario: "test.ts" })).toBe(true);
  const eeprom = await readProject((await import("../samples/nucleo-eeprom/mimop.toml?raw")).default);
  expect(eeprom.components).toEqual(["24c02@0x50,scl=PB8,sda=PB9"]);
  expect(isSampleProject(eeprom)).toBe(true);
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue({ok:true,json:async()=>({version:1,samples:[
    {...sample,id:"press",file:"press.elf",projects:["../../examples/press/mimop.toml"]}
  ]})}));
  const { getSamplesForBoard, loadSampleScenario } = await import("./samples");
  const press = (await getSamplesForBoard("pico")).find(s=>s.id==="press")!;
  expect(press).toMatchObject({file:"press.elf",seed:"42"});
  expect(await loadSampleScenario(press.scenario!)).toContain("ready");
});

it("opens the Pico display and matrix projects with their wiring", async () => {
  const { readProject } = await import("./samples");
  const matrix = await readProject((await import("../samples/rp2040-ws2812/mimop.toml?raw")).default);
  expect(matrix.components).toEqual(["ws2812,pin=GP16,width=32,height=8,order=grb"]);
  const lcd = await readProject((await import("../samples/rp2040-st7789/mimop.toml?raw")).default);
  expect(lcd.components[0]).toContain("height=135,x_offset=0,y_offset=53");
});
