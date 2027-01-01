import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.sleep("400us");
  const pixel = s.pixel(1);
  if (pixel?.join(",") !== "1,3,254") throw new Error("Unexpected pixel colour");
}
