// Nucleo-F411RE irq_demo.s: essiun run irq_demo.elf --board nucleo-f411re --scenario examples/scenarios/nucleo_irq_echo_b1.ts
import type { Scenario } from "essiun-scenario";

export default async function (s: Scenario<"nucleo-f411re">) {
  // At 16 MHz, the 11-byte banner takes about 1 ms at 115200 baud.
  await s.wait(s.uart(0).line("IRQ ready"), { within: "100ms" });

  s.uart(0).send("echo\n", { baud: 115200 });
  await s.wait(s.uart(0).line("echo"), { within: "20ms" });

  s.button("B1").press();
  // The EXTI handler writes a bare B; echoing a newline terminates that line.
  s.uart(0).send("\n", { baud: 115200 });
  await s.wait(s.uart(0).line("B"), { within: "10ms" });

  // LD2 (PA5) half period: 4 SysTick wraps of 4096 cycles (1.024 ms) before
  // B1, one wrap (0.256 ms) after it. A 400 us bound only holds at the fast rate.
  const edge = await s.wait(s.gpio("PA5").edge(), { within: "2ms" });
  await s.wait(s.gpio("PA5").edge(), { within: "400us", from: edge });
}
