import { expect, it, vi } from "vitest";
import { parseLimit, parseSeed, readDraft, writeDraft } from "./options";

it("validates decimal u64 seeds and virtual time limits", () => {
  expect(parseSeed("18446744073709551615")).toBe("18446744073709551615");
  expect(parseSeed("18446744073709551616")).toBeNull();
  expect(parseSeed("-1")).toBeNull();
  expect(parseSeed("1.5")).toBeNull();
  expect(parseLimit("1.5ms", 125_000_000)).toBe(187_500);
  expect(parseLimit("2s", 125_000_000)).toBe(250_000_000);
  expect(parseLimit("", 125_000_000)).toBeUndefined();
  expect(parseLimit("1min", 125_000_000)).toBeNull();
});

it("tolerates unavailable localStorage", () => {
  const getter = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw Error("blocked"); });
  const setter = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw Error("blocked"); });
  expect(readDraft("pico")).toBe("");
  expect(() => writeDraft("pico", "draft")).not.toThrow();
  getter.mockRestore();
  setter.mockRestore();
});

it("keeps separate drafts for each board", () => {
  writeDraft("pico", "pico draft");
  writeDraft("arduino-uno", "uno draft");
  expect(readDraft("pico")).toBe("pico draft");
  expect(readDraft("arduino-uno")).toBe("uno draft");
});
