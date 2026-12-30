import { expect, it, vi } from "vitest";
import { openProject, projectArchive } from "./projectFiles";
import { Arrangement } from "./workbench/arrangement";
import { readZip } from "./projectZip";

vi.mock("./wasm", async () => ({
  initWasm: async () => {},
  parse_project: (await import("../bindings/pkg-node/mimop_wasm")).parse_project,
}));

it("saves firmware, wiring, positions, seed and scenario for the same board", async () => {
  const specs = ["button,pin=GP1,name=A", "24c02@0x50,scl=GP7,sda=GP6,i2c=1"];
  const layout = new Arrangement({ only: true, at: { [specs[0]]: { x: 7, y: 8 } } });
  const bytes = Uint8Array.of(1, 2);
  const zip = await projectArchive("pico", "Example", "app.elf", bytes, specs, layout, "hello", "42");
  const files = await readZip(zip);
  expect(files.size).toBe(3);
  const opened = await openProject("pico", zip, "example.zip");
  expect(opened.project.components).toEqual(specs);
  expect(opened.project.at).toEqual(layout.at);
  expect(opened.project.componentsOnly).toBe(true);
  expect(opened.project.seed).toBe("42");
  expect(opened.draft).toBe("hello");
  expect(Array.from(opened.bytes)).toEqual([1, 2]);
  await expect(openProject("blue-pill", zip, "example.zip")).rejects.toThrow(/pico/);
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
