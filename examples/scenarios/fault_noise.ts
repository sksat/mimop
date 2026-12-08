// Pico s1.c: essiun run s1.elf --scenario examples/scenarios/fault_noise.ts --record-input replay.toml
import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  const noise = s.rng("noise");
  // s1.c links code at SRAM start and uses the stack at 0x20042000.
  for (let i = 0; i < 3; i++) {
    s.fault.uartRxError(0, [noise.int(0, 255)], "framing");
    s.fault.sramXor(0x20020000 + i, 1 << noise.int(0, 7));
    await s.sleep("1ms");
  }
  s.gpio(2).set(true);
  await s.wait(s.gpio(25).rise(), { within: "100ms" });
  await s.wait(s.uart(0).line("pressed"), { within: "100ms" });
}
