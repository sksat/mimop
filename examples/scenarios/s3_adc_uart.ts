// Pico s3.c: essiun run s3.elf --scenario examples/scenarios/s3_adc_uart.ts
import type { Scenario } from "essiun-scenario";
export default async function (s: Scenario<"pico">) {
  await s.wait(s.uart(0).line("ready"), { within: "1s" });
  await Promise.all([
    (async () => {
      for (let mv = 0; mv <= 2500; mv += 500) {
        s.adc(0).setMillivolts(mv);
        if (mv < 2500) await s.sleep("10ms");
      }
    })(),
    (async () => {
      await s.sleep("5ms");
      s.uart(0).send("READ\n", { baud: 115200 });
      await s.wait(s.uart(0).line("TEMP LOW"), { within: "20ms" });
      await s.sleep("30ms");
      s.uart(0).send("READ\n", { baud: 115200 });
      await s.wait(s.uart(0).line("TEMP OK"), { within: "20ms" });
    })(),
  ]);
}
