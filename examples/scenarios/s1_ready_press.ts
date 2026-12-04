// Pico s1.c: essiun run s1.elf --scenario examples/scenarios/s1_ready_press.ts
import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  const edge = await s.wait(s.gpio(25).rise(), { within: "100ms" });
  s.log("GPIO25 rise", edge.tick);
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
