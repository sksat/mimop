// Pico s6.c: essiun run s6.elf --scenario examples/scenarios/s6_mirror_monitor.ts
import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"pico">) {
  const rng = s.rng("pulses");
  s.monitor.implies(s.gpio(3).rise(), s.gpio(4).rise(), "10ms");
  for (let i = 0; i < 3; i++) {
    s.gpio(3).set(true);
    await s.sleep("3ms");
    s.gpio(3).set(false);
    await s.sleep(s.ms(rng.int(2, 4)));
  }
  await s.sleep("10ms");
}
