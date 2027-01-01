import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  const button = s.gpio(2);
  const led = s.gpio(25);
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  for (let i = 0; i < 2; i++) {
    button.set(false);
    await s.wait(led.rise(), { within: "100ms" });
    await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
    button.release();
    await s.wait(led.fall(), { within: "100ms" });
    await s.wait(s.uart(0).line("released"), { within: "100ms" });
  }
}
