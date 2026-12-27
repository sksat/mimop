import { expect, it } from "vitest";
import { summary } from "./summary";

it("identifies ARP and IP peers", () => {
  const f = new Uint8Array(60);
  f.set([8,6,0,1,8,0,6,4,0,1], 12);
  f.set([192,168,1,1],38);
  expect(summary(f)).toContain("ARP who-has 192.168.1.1");
  f[21] = 2;
  expect(summary(f)).toContain("is-at 00:00:00:00:00:00");
  f.set([8,0,0x45,0,0,40,0,0,0,0,64,17],12);
  f.set([1,2,3,4,5,6,7,8,0,80,0,53,0,20],26);
  f[46] = 0x50;
  for (const [id, name] of [[17,"UDP"],[6,"TCP"],[1,"ICMP"]] as const) {
    f[23] = id;
    expect(summary(f)).toContain(name);
    expect(summary(f)).toContain(id === 1 ? "1.2.3.4" : "1.2.3.4:80 → 5.6.7.8:53");
    for (let i = 0; i < f.length; i++) expect(summary(f.slice(0,i))).not.toMatch(/undefined|NaN/);
  }
  f[14] = 0xff;
  expect(summary(f)).toContain("IPv4");
  f.set([0x86,0xdd],12);
  expect(summary(f)).toContain("IPv6");
  f.set([0x88,0xcc],12);
  expect(summary(f)).toContain("LLDP");
  f.set([0xab,0xcd],12);
  expect(summary(f)).toContain("0xabcd");
});

it("counts payload bytes and rejects transport headers outside IPv4", () => {
  const f = new Uint8Array(80);
  f.set([8,0,0x45,0,0,34,0,0,0,0,64,17],12);
  f.set([0,14,0,0,...new TextEncoder().encode("ping 1")],38);
  expect(summary(f)).toMatch(/UDP .* len 6$/);
  f.set([5,200],38);
  f[20] = 0x20;
  expect(summary(f)).toMatch(/^IPv4 fragment .* len 14$/);
  f[20] = 0;
  f[38] = 0;
  f[39] = 7;
  expect(summary(f)).toContain("malformed");
  f[23] = 6;
  expect(summary(f)).toContain("malformed");
  f[17] = 50;
  f[46] = 0x60;
  expect(summary(f)).toMatch(/TCP .* len 6$/);
  f[46] = 0x80;
  expect(summary(f)).toContain("malformed");
  for (const protocol of [1, 99]) {
    f[23] = protocol;
    expect(summary(f)).toMatch(/len 30$/);
  }
});
