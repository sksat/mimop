import { expect, it } from "vitest";
import { dump, parseHex, viewport } from "./hex";
import { TerminalPort } from "./session";

it("groups bytes and renders only printable ASCII", () => {
  const port = new TerminalPort();
  port.append(Uint8Array.of(0, 31, 32, 65, 126, 127, 128, 255));
  port.append("abcdefghZ");
  expect(dump(port, 16)).toBe(
    "00000000  00 1f 20 41 7e 7f 80 ff  61 62 63 64 65 66 67 68  |.. A~...abcdefgh|\n" +
    "00000010  5a" + " ".repeat(48) + "|Z|");
});

it("keeps absolute columns across eviction and grows the partial line", () => {
  const port = new TerminalPort(10);
  port.append("0123456789abcdefG");
  expect(dump(port, 8).split("\n")).toEqual([
    "00000000  " + " ".repeat(21) + "37  |       7|",
    "00000008  38 39 61 62 63 64 65 66  |89abcdef|",
    "00000010  47" + " ".repeat(23) + "|G|",
  ]);
  port.append("H");
  expect(dump(port, 8)).toMatch(/^00000008.*\n00000010 {2}47 48 +\|GH\|$/);
  port.reset(2);
  expect(dump(port, 8)).toBe("");
});

it("bounds rendering and anchors the same byte until it expires", () => {
  const tail = viewport(100000, 100000, 16, 10);
  expect(tail).toMatchObject({ start: 99840, count: 10 });
  expect(viewport(100040, 100000, 16, 10, 160).start).toBe(160);
  expect(viewport(100040, 100000, 8, 10, 160).start).toBe(160);
  expect(viewport(100200, 100000, 8, 10, 160).start).toBe(200);
});

it("accepts whole bytes without an implicit newline", () => {
  expect(parseHex(" 68 65\t0D ff00 ")).toEqual(Uint8Array.of(104, 101, 13, 255, 0));
  for (const bad of ["f", "01 0z", "0x41", "1 2", "-1", " "]) expect(parseHex(bad)).toBeNull();
});
