import { describe, expect, it } from "vitest";
import { examplesForBoard, parseExample } from "./examples";

it("derives board and sample from the example source", () => {
  expect(parseExample("s1_ready_press.ts", '// Pico s1.c: run\nexport default (s: Scenario<"pico">) => {}'))
    .toMatchObject({ id: "s1_ready_press", boards: ["pico"], sampleId: "scenario-s1" });
  expect(parseExample("uno_button_led.ts", '// Arduino UNO uno.S: run\nexport default (s: Scenario<"arduino-uno">) => {}'))
    .toMatchObject({ boards: ["arduino-uno"], sampleId: "scenario-uno" });
});

describe("board filtering", () => {
  it("does not reuse Pico examples on Pico 2 or XIAO", async () => {
    expect((await examplesForBoard("pico")).map((example) => example.id)).toContain("s1_ready_press");
    expect(await examplesForBoard("pico2")).toEqual([]);
    expect(await examplesForBoard("xiao-rp2040")).toEqual([]);
    expect((await examplesForBoard("arduino-uno")).map((example) => example.id)).toEqual(["uno_button_led"]);
  });
});
