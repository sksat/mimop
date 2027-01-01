import { describe, expect, it } from "vitest";
import { BOARDS } from "../boards";
import { headerPins } from "@sksat/mimop-component-view";
import { componentExamples } from "./examples";
import { componentKinds, draftComponent, draftError, draftSpec, type ComponentId } from "./components";
import type { Board } from "../wasm";

function add(id: ComponentId, board: Board, specs: string[]) {
  const draft = draftComponent(componentKinds(board).find(kind => kind.id === id)!, board, specs, () => true);
  return { spec: draftSpec(draft, draft.values, board), error: draftError(draft, draft.values, board) };
}

it("offers the usual wiring first", () => {
  for (const { id: board } of BOARDS) {
    for (const kind of componentKinds(board)) {
      const example = componentExamples(board).find(spec => spec.startsWith(kind.id === "eeprom" ? "24c02" : kind.id));
      const names = headerPins(board).map(({ name }) => name);
      const fits = kind.signals.every(signal => names.includes(example?.match(new RegExp(`,${signal}=(\\w+)`))?.[1] ?? ""));
      if (example && fits) expect(add(kind.id, board, []).spec).toBe(example.replace(/name=.*/, "name=A"));
    }
  }
});

it("knows the header pins of every board under the names that specs use", () => {
  for (const { id } of BOARDS) {
    const pins = headerPins(id);
    expect(pins.length, id).toBeGreaterThan(10);
    expect(new Set(pins.map(({ name }) => name)).size).toBe(pins.length);
  }
  expect(headerPins("nucleo-f411re").find(({ name }) => name === "PA5")).toMatchObject({ gpio: 5, aliases: expect.arrayContaining(["D13"]) });
  expect(headerPins("xiao-rp2040").find(({ name }) => name === "GP2")?.aliases).toContain("D8");
});

describe("a second component", () => {
  it("takes a free memory bank, which SRAM and NOR share", () => {
    const specs: string[] = [];
    for (const id of ["sram", "nor", "sdram", "nand", "sram", "nor", "sdram"] as const) {
      const { spec, error } = add(id, "nucleo-h743zi2", specs);
      expect(error).toBeUndefined();
      specs.push(spec);
    }
    expect(specs.map(spec => spec.split(",").slice(0, 2).join(" "))).toEqual([
      "sram bank=1", "nor bank=2", "sdram bank=1", "nand bank=1", "sram bank=3", "nor bank=4", "sdram bank=2"]);
    for (const id of ["sram", "nor", "sdram", "nand"] as const) {
      expect(add(id, "nucleo-h743zi2", specs).error).toBe("Every bank for this memory is in use.");
    }
  });

  it("shares the bus and takes its own chip select", () => {
    const first = add("w25q16", "nucleo-f411re", []).spec;
    const second = add("w25q16", "nucleo-f411re", [first]);
    expect(second.error).toBeUndefined();
    expect(second.spec).toMatch(/^w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=(?!PB6)/);
  });

  it("moves to the other SPI block when the display and the sticks leave no pins", () => {
    const game = [
      "st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,rst=GP20,bl=GP21",
      "joystick,up=GP3,down=GP4,left=GP2,right=GP5,press=GP6,name=A",
      "joystick,up=GP8,down=GP9,left=GP7,right=GP10,press=GP11,name=B",
    ];
    const { spec, error } = add("w25q16", "pico", game);
    expect(error).toBeUndefined();
    expect(spec).toMatch(/^w25q16,sck=GP14,mosi=GP15,miso=GP12,cs=GP(13|22|26|27|28)$/);
  });

  it("gets another I2C address", () => {
    const first = add("eeprom", "blue-pill", []).spec;
    expect(add("eeprom", "blue-pill", [first]).spec).toBe("24c02@0x51,scl=PB6,sda=PB7");
  });

  it("never takes the pin of a button on the board", () => {
    let specs: string[] = [];
    for (let i = 0; i < 6; i++) specs = [...specs, add("joystick", "nucleo-f411re", specs).spec];
    expect(specs.join()).not.toMatch(/PC13\b/);
    // The Arduino headers come before the morpho pins.
    const names = new Map(headerPins("nucleo-f411re").map(({ name, aliases }) => [name, aliases.join()]));
    for (const [, pin] of specs[0].matchAll(/=(P\w+)/g)) expect(names.get(pin)).toMatch(/\b[AD]\d+/);
  });

  it("asks for pins when none are free", () => {
    const all = headerPins("xiao-rp2040").map(({ name }, i) => `button,pin=${name},name=N${i}`);
    expect(add("button", "xiao-rp2040", all).error).toBe("Choose a pin for PIN.");
  });
});

describe("pins that the user chooses", () => {
  function choose(id: ComponentId, board: Board, pins: Record<string, string>) {
    const draft = draftComponent(componentKinds(board).find(kind => kind.id === id)!, board, [], () => true);
    const values = { ...draft.values, ...pins };
    return { spec: draftSpec(draft, values, board), error: draftError(draft, values, board) };
  }

  it("have to belong to one SPI block on RP boards", () => {
    expect(choose("w25q16", "pico", { mosi: "GP11" }).error).toContain("different SPI blocks");
    expect(choose("w25q16", "pico", { sck: "GP10", mosi: "GP11", miso: "GP8" }).error).toBeUndefined();
  });

  it("decide the controller on boards where the proposed pins reach two", () => {
    expect(choose("w25q16", "nucleo-h743zi2", { cs: "PD14" }).spec).toMatch(/,cs=PD14,spi=1$/);
    expect(choose("w25q16", "nucleo-h743zi2", { sck: "PC10", mosi: "PC12", miso: "PC11" }).spec).not.toContain("spi=");
  });
});

it("lets LEDs observe the same pad without reserving it", () => {
  const led = add("led", "pico", ["button,pin=GP2,name=A", "led,pin=GP2,name=B"]);
  expect(led.spec).toBe("led,pin=GP2,name=C");
  expect(led.error).toBeUndefined();
  expect(add("button", "pico", ["led,pin=GP7,name=D"]).spec).toBe("button,pin=GP7,name=A");
});

it("passes the display crop to the component parser", () => {
  const draft = draftComponent(componentKinds("pico").find(kind => kind.id === "st7789")!, "pico", [], () => true);
  const values = { ...draft.values, height: "135", y_offset: "53" };
  expect(draftSpec(draft, values, "pico")).toContain(",height=135,y_offset=53");
});
