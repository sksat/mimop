// Intentionally failing Pico s6.c fixture: mimop run s6.elf --scenario mimop/tests/fixtures/scenario/s6_too_tight.ts
import type { Scenario } from "mimop-scenario";
export default async function (s: Scenario<"pico">) {
  s.monitor.implies(s.gpio(3).rise(), s.gpio(4).rise(), "10us");
  s.gpio(3).set(true);
  await s.sleep("3ms");
}
