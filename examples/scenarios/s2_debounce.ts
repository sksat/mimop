// Pico s2.c: essiun run s2.elf --scenario examples/scenarios/s2_debounce.ts
import type { Scenario, Rng } from "essiun-scenario";
async function bouncingPress(s: Scenario<"pico">, pin: number, rng: Rng) {
  for (let i = 0; i < 8; i++) {
    s.gpio(pin).set(rng.bool());
    await s.sleep("200us");
  }
  s.gpio(pin).set(true);
  await s.sleep("20ms");
  s.gpio(pin).set(false);
  await s.sleep("12ms");
}
export default async function (s: Scenario<"pico">) {
  const rises = s.count(s.gpio(25).rise());
  await bouncingPress(s, 3, s.rng("bounce"));
  rises.expect(1);
}
