import type { Scenario } from "mimop-scenario";

export default async function (s: Scenario<"pico">) {
  await s.sleep("400us");
  const pixel = s.pixel(1);
  if (pixel?.join(",") !== "36,108,219") throw new Error("Unexpected pixel colour");
}
