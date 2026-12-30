import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
