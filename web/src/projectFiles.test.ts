import { expect, it, vi } from "vitest";
import { openProject, projectArchive } from "./projectFiles";
import { Arrangement } from "./workbench/arrangement";
import { readZip } from "./projectZip";

vi.mock("./session/worker", async () => {
  const { parse_project } = await import("../bindings/pkg-node/mimop_wasm");
  return { readProjectFile: async (source: string) => parse_project(source) };
});

it("saves firmware, wiring, positions, seed and scenario for the same board", async () => {
  const specs = ["button,pin=GP1,name=A", "24c02@0x50,scl=GP7,sda=GP6,i2c=1"];
  const layout = new Arrangement({ at: { [specs[0]]: { x: 7, y: 8 } } });
  const bytes = Uint8Array.of(1, 2);
  const zip = await projectArchive("pico", "Example", "app.elf", bytes, specs, layout, "hello", "42");
  const files = await readZip(zip);
  expect(files.size).toBe(3);
  const opened = await openProject("pico", zip, "example.zip");
  expect(opened.project.components).toEqual(specs);
  expect(opened.project.at).toEqual(layout.at);
  expect(opened.project.seed).toBe("42");
  expect(opened.draft).toBe("hello");
  expect(Array.from(opened.bytes)).toEqual([1, 2]);
  expect((await openProject("blue-pill", zip, "example.zip")).project.boards).toEqual(["pico"]);
  expect(opened.project.fixedSysClock).toBe(false);
});

it("saves the fixed clk_sys", async () => {
  const zip = await projectArchive(
    "pico", "Game", "app.elf", Uint8Array.of(1), [], new Arrangement({}), "", "0", true,
  );
  expect((await openProject("pico", zip, "game.zip")).project.fixedSysClock).toBe(true);
});

it("resolves a bare catalogue project only through its listed ELF", async () => {
  const { default: text } = await import("../samples/rp2040-blink/pico/mimop.toml?raw");
  const sample = {
    id: "rp2040-blink",
    projects: ["rp2040-blink/pico/mimop.toml"],
    file: "rp2040-blink.elf",
    source: [],
    size: 2,
    sha256: "0".repeat(64),
    license: "MIT",
  };
  const fetch = vi
    .fn()
    .mockResolvedValueOnce({ ok: true, json: async () => ({ version: 1, samples: [sample] }) })
    .mockResolvedValueOnce({ ok: true, arrayBuffer: async () => Uint8Array.of(1, 2).buffer });
  vi.stubGlobal("fetch", fetch);
  try {
    const opened = await openProject("pico", new TextEncoder().encode(text), "mimop.toml");
    expect(Array.from(opened.bytes)).toEqual([1, 2]);
    await expect(
      openProject(
        "pico",
        new TextEncoder().encode(text.replace("rp2040-blink.elf", "unknown.elf")),
        "mimop.toml",
      ),
    ).rejects.toThrow();
    expect(fetch).toHaveBeenCalledTimes(2);
  } finally {
    vi.unstubAllGlobals();
  }
});

it("requires the registered board for projects and shares",async()=>{
  const {setNativeBoard}=await import("./nativeBoard");
  const {decodeShareFragment,encodeShareFragment}=await import("./share/link");
  const panel="panel" as import("./wasm").Board;
  const {parseBoardView}=await import("@sksat/mimop-component-view");
  const view=parseBoardView((await import("./panel.fixture.json")).default);
  setNativeBoard(panel,{pins:[],ports:[0],leds:1,profile:"nucleo-f411re"},view);
  const zip=await projectArchive(panel,"Panel","blink.elf",Uint8Array.of(1),[],new Arrangement({}),"","0");
  expect((await openProject(panel,zip,"panel.zip")).project.boards).toEqual([panel]);
  expect((await openProject(panel,zip,"panel.zip")).project.view).toBe("board-view.json");
  const files=await readZip(zip);
  expect(JSON.parse(new TextDecoder().decode(files.get("board-view.json")))).toEqual(view);
  const hash=await encodeShareFragment({v:1,board:panel});
  expect(JSON.parse(new URLSearchParams(hash.slice(1)).get("view")!)).toEqual(view);
  expect((await decodeShareFragment(hash)).board).toBe(panel);
  setNativeBoard("pico");
  await expect(openProject("pico",zip,"panel.zip")).rejects.toThrow(/panel/);
  await expect(decodeShareFragment(hash)).rejects.toThrow(/panel/);
});
