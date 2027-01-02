import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Sample } from "../samples";
import { decodeShareFragment } from "../share/link";
import { Arrangement } from "../workbench/arrangement";
import { isOwnAddress, useProjectAddress } from "./useProjectAddress";

type Options = Parameters<typeof useProjectAddress>[0];
const sample: Sample = {
  id: "press", file: "press.elf", title: "Press", boards: ["pico"], description: "", size: 1, sha256: "", license: "MIT", source: [],
  components: ["button,pin=GP2"],
};
const empty: Options = {
  hold: false, unchanged: false, board: "pico", title: "Untitled", source: null, loaded: false, fileName: null,
  arrangement: new Arrangement(), targetSpeed: 1, seed: "0", analog: new Map(),
};
const opened: Options = {
  ...empty, unchanged: true, title: "Press", source: { kind: "sample", sample }, loaded: true, fileName: "press.elf",
  bootConfig: { mmio: "strict", bootRom: null, components: ["button,pin=GP2"] },
};
const address = () => location.search + location.hash;
const settle = () => act(() => new Promise(resolve => setTimeout(resolve, 400)));

beforeEach(() => history.replaceState(null, "", "/?board=pico"));
afterEach(() => vi.restoreAllMocks());

it("leaves the address of an empty project and of an unchanged sample short", async () => {
  const hook = renderHook(useProjectAddress, { initialProps: empty });
  await settle();
  expect(address()).toBe("?board=pico");
  expect(isOwnAddress()).toBe(false);
  hook.rerender(opened);
  await settle();
  expect(address()).toBe("?project=press");
  expect(isOwnAddress()).toBe(true);
});

it("follows changes, and returns to the short address", async () => {
  const hook = renderHook(useProjectAddress, { initialProps: { ...opened, unchanged: false, scenario: "run()" } as Options });
  await settle();
  expect(location.search).toBe("?project=press");
  expect(await decodeShareFragment(location.hash)).toMatchObject({ sample: "press", scn: "run()", components: ["button,pin=GP2"] });
  hook.rerender({ ...opened, targetSpeed: 0.5 });
  await settle();
  expect((await decodeShareFragment(location.hash)).speed).toBe(0.5);
  hook.rerender(opened);
  await settle();
  expect(address()).toBe("?project=press");
});

it("writes moves of components", async () => {
  const arrangement = new Arrangement();
  renderHook(useProjectAddress, { initialProps: { ...opened, unchanged: false, arrangement } });
  await settle();
  act(() => arrangement.move("board", { x: 5, y: 6 }));
  await settle();
  expect((await decodeShareFragment(location.hash)).layout?.moves).toEqual({ board: { x: 5, y: 6 } });
});

it("names a firmware that is still to be opened", async () => {
  const waiting: Options = { ...empty, missing: ["big.elf"] };
  const hook = renderHook(useProjectAddress, { initialProps: waiting });
  await settle();
  expect((await decodeShareFragment(location.hash)).missing).toEqual(["big.elf"]);
  const file = { kind: "file", name: "big.elf", bytes: new Uint8Array([0x7f, 0x45, 0x4c, 0x46]) } as const;
  hook.rerender({ ...waiting, source: file, loaded: true, fileName: "big.elf" });
  await settle();
  const state = await decodeShareFragment(location.hash);
  expect(state.missing).toBeUndefined();
  expect(state.elf?.name).toBe("big.elf");
});

it("writes at most once per interval during a stream of changes", async () => {
  const replace = vi.spyOn(history, "replaceState");
  const hook = renderHook(useProjectAddress, { initialProps: opened });
  for (let i = 1; i <= 40; i++) {
    hook.rerender({ ...opened, analog: new Map([[0, i]]) });
    await act(() => new Promise(resolve => setTimeout(resolve, 20)));
  }
  await settle();
  expect(replace.mock.calls.length).toBeGreaterThan(1);
  expect(replace.mock.calls.length).toBeLessThan(8);
  expect((await decodeShareFragment(location.hash)).adc).toEqual([{ channel: 0, millivolts: 40 }]);
});

it("keeps the address while it is being opened", async () => {
  history.replaceState(null, "", "/?board=pico#v=1&board=pico&sample=press");
  const hook = renderHook(useProjectAddress, { initialProps: { ...empty, hold: true } });
  await settle();
  expect(location.hash).toBe("#v=1&board=pico&sample=press");
  hook.unmount();
  await settle();
  expect(location.hash).toBe("#v=1&board=pico&sample=press");
});
