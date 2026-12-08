import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"pico">) {
  const noise = s.rng("noise");
  for (let i = 0; i < 8; i++) {
    const byte = noise.int(0, 255);
    const bit = noise.int(0, 7);
    s.fault.uartRxError(0, [byte], "framing");
    s.fault.sramXor(0x20000100 + i, 1 << bit);
    await s.sleep("1ms");
  }
}
