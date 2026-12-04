// Arduino UNO uno.S: essiun run uno.elf --board arduino-uno --scenario examples/scenarios/uno_button_led.ts
import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"arduino-uno">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio("D2").set(true);
  await s.wait(s.gpio("D13").rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("led"), { within: "100ms" });
}
