import { expect, it } from "vitest";
import type { Sample } from "../samples";
import { Arrangement } from "../workbench/arrangement";
import { addressFragment, shareState, type ProjectState } from "./currentState";
import { decodeShareFragment } from "./link";

const sample: Sample = {
  id: "press", file: "press.elf", title: "Press", boards: ["pico"], description: "", size: 1, sha256: "", license: "MIT", source: [],
  components: ["button,pin=GP2"], scenario: "press.ts", seed: "7",
};
const config = (components: string[]) => ({ mmio: "strict" as const, bootRom: null, components });
const project: ProjectState = {
  board: "pico", title: "Press", source: { kind: "sample", sample }, loaded: true, fileName: "press.elf", targetSpeed: 1,
  scenario: "run()", seed: "7", bootConfig: config(["button,pin=GP3"]),
};
const file = (bytes: Uint8Array): ProjectState["source"] => ({ kind: "file", name: "mine.elf", bytes });
const elf = (size: number) => {
  const bytes = new Uint8Array(size);
  let seed = 1;
  for (let i = 0; i < size; i++) bytes[i] = (seed = Math.imul(seed, 1103515245) + 12345) >>> 16;
  bytes.set([0x7f, 0x45, 0x4c, 0x46]);
  return bytes;
};

it("describes the changed parts of a sample project", async () => {
  const arrangement = new Arrangement();
  arrangement.move("board", { x: 3, y: 4 });
  const state = await decodeShareFragment(await addressFragment(shareState({ ...project, arrangement, analog: new Map([[0, 1650]]) })));
  expect(state).toMatchObject({
    board: "pico", sample: "press", components: ["button,pin=GP3"], scn: "run()", seed: "7", speed: 1,
    layout: { moves: { board: { x: 3, y: 4 } } }, adc: [{ channel: 0, millivolts: 1650 }], ignored: [],
  });
  expect(state.title).toBeUndefined();
});

it("says that the components, scenario and seed of the sample were removed", async () => {
  const state = await decodeShareFragment(await addressFragment(shareState({ ...project, scenario: "", seed: "0", bootConfig: config([]) })));
  expect(state).toMatchObject({ sample: "press", components: [], scn: "", seed: "0" });
});

it("leaves the scenario to the sample when it is not given", () => {
  expect(shareState({ ...project, scenario: undefined }).scn).toBeUndefined();
});

it("holds small firmware with the title of the project", async () => {
  const state = await decodeShareFragment(await addressFragment(shareState({ ...project, title: "Mine", source: file(elf(100)), fileName: "mine.elf" })));
  expect(state.elf).toEqual({ name: "mine.elf", bytes: elf(100) });
  expect(state.title).toBe("Mine");
  expect(state.missing).toBeUndefined();
});

it.each([40_000, 2 * 1024 * 1024])("names firmware of %i bytes that does not fit, and keeps the rest", async size => {
  const own = { ...project, source: file(elf(size)), fileName: "mine.elf" };
  for (let i = 0; i < 2; i++) {
    const state = await decodeShareFragment(await addressFragment(shareState(own)));
    expect(state).toMatchObject({ missing: ["mine.elf"], components: ["button,pin=GP3"], scn: "run()" });
    expect(state.elf).toBeUndefined();
  }
});

it("drops the firmware before a scenario, and a scenario that is too long by itself", async () => {
  const scenario = [...elf(20_000)].map(byte => String.fromCharCode(97 + byte % 26)).join("");
  const both = await decodeShareFragment(await addressFragment(shareState({ ...project, title: "x".repeat(800), source: file(elf(24_500)), fileName: "mine.elf", scenario })));
  expect(both).toMatchObject({ missing: ["mine.elf"], scn: scenario });
  const long = await decodeShareFragment(await addressFragment(shareState({ ...project, scenario: scenario.repeat(5) })));
  expect(long).toMatchObject({ missing: ["scenario"], sample: "press" });
});
