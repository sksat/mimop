import { expect, it } from "vitest";
import { decodeFrames, FrameLog } from "./frames";

it("decodes concatenated records and rejects incomplete headers and payloads", () => {
  const bytes = Uint8Array.of(9, 1,0,0,0,0,0,0,1, 1,2,0, 3,4).subarray(1);
  expect(decodeFrames(Uint8Array.of(...bytes, ...bytes))).toEqual(Array(2).fill({
    ns: (1n << 56n) + 1n, source: 1, data: Uint8Array.of(3,4),
  }));
  for (let i = 1; i < bytes.length; i++) expect(() => decodeFrames(bytes.slice(0, i))).toThrow(/truncated/);
});

it("evicts oldest first at both limits", () => {
  const log = new FrameLog();
  for (let i = 0; i < 10002; i++) log.append([{ ns: BigInt(i), source: 0, data: new Uint8Array() }]);
  expect(log.dropped).toBe(2);
  expect(log.frames()[0].ns).toBe(2n);
  expect(log.frames(200)[0].ns).toBe(9802n);
  for (let i = 0; i < 257; i++) log.append([{ ns: BigInt(i), source: 1, data: new Uint8Array(32768) }]);
  expect(log.frames()).toHaveLength(256);
  expect(log.frames()[0].ns).toBe(1n);
  expect(log.dropped).toBe(10003);
});
