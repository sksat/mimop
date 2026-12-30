import { expect, it } from "vitest";
import { NUCLEO144, connectors } from "./nucleo144";
import { pinLabel } from "./pinLabel";

it("covers every numbered position and every Zio signal once", () => {
  const signals = new Set<string>();
  for (const [index, pins] of Object.values(connectors).entries()) {
    const count = [20, 16, 30, 34, 70, 70][index];
    expect(pins.map(p => p.pin)).toEqual(Array.from({ length: count }, (_, i) => i + 1));
    for (const { pad, gpio, label } of pins) {
      if (pad) {
        expect(pad).toMatch(/^P[A-H](?:[0-9]|1[0-5])$/);
        const n = (pad.charCodeAt(1) - 65) * 16 + Number(pad.slice(2));
        expect(gpio).toBe(n < 64 ? n : undefined);
      } else {
        expect(label).toMatch(/^(?:NC|IOREF|NRST|3V3(_VDD)?|5V(_EXT|_USB_STLK)?|A?GND|VIN|VREFP|AVDD|BOOT0|VBAT)$/);
      }
      if (/^[AD]\d+$/.test(label)) {
        expect(pad).toBeDefined();
        expect(signals.has(label)).toBe(false);
        signals.add(label);
      }
    }
  }
  for (const [prefix, count] of [["D", 73], ["A", 9]] as const) {
    for (let i = 0; i < count; i++) expect(signals.has(prefix + i)).toBe(true);
  }
});

it("uses the default MB1364 bridges and keeps the VCP separate from D0/D1", () => {
  expect(connectors.CN7[13]).toMatchObject({ label: "D11", pad: "PB5", gpio: 21 });
  expect(connectors.CN10[15]).toMatchObject({ label: "D0", pad: "PB7" });
  expect(connectors.CN10[13]).toMatchObject({ label: "D1", pad: "PB6" });
  expect(connectors.CN9[8].pad).toBe("PC2");
  expect(connectors.CN9[10].pad).toBe("PF10");
  expect(connectors.CN11[22].gpio).toBe(NUCLEO144.buttonGpio);
  expect(NUCLEO144.vcp).toEqual({ uart: 0, peripheral: "USART3", tx: "PD8", rx: "PD9" });
  expect(NUCLEO144.leds.map(l => [l.label, l.pad, l.color, l.activeHigh])).toEqual([
    ["LD1", "PB0", "green", true], ["LD2", "PE1", "yellow", true], ["LD3", "PB14", "red", true],
  ]);
  expect([23, 22, 21, 45, 56, 57, 64].map(p => pinLabel("nucleo-h743zi2", p)))
    .toEqual(["D0", "D1", "D11", "B1", "PD8", "PD9", undefined]);
});
