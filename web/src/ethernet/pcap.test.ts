import { expect, it } from "vitest";
import { pcap } from "./pcap";

it("writes little-endian nanosecond Ethernet pcap", () => {
  expect([...pcap([{ ns: 2000000123n, source: 1, data: Uint8Array.of(7) }])]).toEqual([
    77,60,178,161, 2,0,4,0, 0,0,0,0, 0,0,0,0, 0,0,4,0, 1,0,0,0,
    2,0,0,0, 123,0,0,0, 1,0,0,0, 1,0,0,0, 7,
  ]);
  expect(() => pcap([{ ns: 4294967296000000000n, source: 0, data: new Uint8Array() }])).toThrow();
});
