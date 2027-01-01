// mimop run can_reply.elf --board nucleo-l476rg --scenario examples/scenarios/nucleo_can_reply.ts
import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"nucleo-l476rg">) {
  const can = s.can(0);
  can.acknowledge();
  await s.sleep("1ms"); // the firmware sets up the controller

  for (const value of [42, 43]) {
    can.send({ id: 0x123, data: [value] });
    const reply = await s.wait(can.frame({ id: 0x456 }), { within: "5ms" });
    if (reply.data[0] !== value) throw Error(`unexpected reply ${reply.data}`);
  }
}
