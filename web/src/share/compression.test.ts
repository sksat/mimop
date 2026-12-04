import { expect, it } from "vitest";
import { deflateRaw, inflateRaw } from "./compression";

it("round trips raw deflate", async () => {
  const bytes = new TextEncoder().encode("hello".repeat(100));
  expect(Array.from(await inflateRaw(await deflateRaw(bytes), bytes.length))).toEqual(Array.from(bytes));
});
it("stops a compressed expansion above the output limit", async () => {
  const compressed = await deflateRaw(new Uint8Array(4 * 1024 * 1024));
  await expect(inflateRaw(compressed, 1024 * 1024)).rejects.toThrow(/too large/i);
});
it("reports corrupt compressed data", async () => {
  await expect(inflateRaw(new Uint8Array([255, 255]), 1024)).rejects.toThrow(/corrupt/i);
});
