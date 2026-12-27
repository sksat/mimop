declare const process: { env: { CI?: string } };
// @ts-expect-error App tsconfig omits Node types; Vitest supplies them.
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { examplesForBoard, parseExample } from "./examples";

const manifestPath = "public/firmware/manifest.json";

it("derives board and sample from the example source", () => {
  expect(parseExample("s1_ready_press.ts", '// Pico s1.c: run\nexport default (s: Scenario<"pico">) => {}'))
    .toMatchObject({ id: "s1_ready_press", boards: ["pico"], sampleId: "scenario-s1" });
  expect(parseExample("uno_button_led.ts", '// Arduino UNO uno.S: run\nexport default (s: Scenario<"arduino-uno">) => {}'))
    .toMatchObject({ boards: ["arduino-uno"], sampleId: "scenario-uno" });
  expect(parseExample("nucleo_irq_echo_b1.ts", '// Nucleo-F411RE irq_demo.s: run\nexport default (s: Scenario<"nucleo-f411re">) => {}'))
    .toMatchObject({ boards: ["nucleo-f411re"], sampleId: "nucleo-uart-irq" });
});

describe("board filtering", () => {
  it("pairs Ethernet with the H7 sample on both boards", async () => {
    for (const board of ["nucleo-h743zi2", "nucleo-h753zi"] as const) {
      expect(await examplesForBoard(board)).toContainEqual(expect.objectContaining({ id: "nucleo_eth_udp", sampleId: "h743-eth-ping" }));
    }
  });

  it("does not reuse Pico examples on Pico 2 or XIAO", async () => {
    expect((await examplesForBoard("pico")).map((example) => example.id)).toContain("s1_ready_press");
    expect(await examplesForBoard("pico2")).toEqual([]);
    expect(await examplesForBoard("xiao-rp2040")).toEqual([]);
    expect((await examplesForBoard("arduino-uno")).map((example) => example.id)).toEqual(["uno_button_led"]);
    const nucleo = await examplesForBoard("nucleo-f411re");
    expect(nucleo.map((example) => example.id)).toContain("nucleo_irq_echo_b1");
  });

  it.skipIf(!existsSync(manifestPath) && !process.env.CI)("pairs the Nucleo example with a bundled sample", async () => {
    const manifest = JSON.parse(readFileSync(manifestPath, "utf8")) as { samples: { id: string }[] };
    const nucleo = await examplesForBoard("nucleo-f411re");
    expect(manifest.samples.map((sample) => sample.id)).toContain(nucleo[0].sampleId);
  });
});

it("offers the embassy example without a bundled sample on both H7 boards", async () => {
  for (const board of ["nucleo-h743zi2", "nucleo-h753zi"] as const) {
    const example = (await examplesForBoard(board)).find((item) => item.id === "nucleo_embassy_udp");
    expect(example).toBeDefined();
    expect(example?.sampleId).toBeUndefined();
  }
});
