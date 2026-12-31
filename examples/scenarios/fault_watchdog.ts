// Pico s7.c: mimop run s7.elf --scenario examples/scenarios/fault_watchdog.ts
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  // The LED is on while the button is held.
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "10ms" });

  s.fault.watchdogReset();
  await s.wait(s.gpio(25).fall(), { within: "10ms" });

  // The firmware starts again, follows the button as before, and reports the cause.
  await s.wait(s.gpio(25).rise(), { within: "10ms" });
  await s.wait(s.uart(0).line("recovered from a watchdog reset"), { within: "100ms" });
}
