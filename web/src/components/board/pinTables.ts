import type { BoardConfig } from "./Renderer";

// AVR GPIO snapshots use PB=0..7, PC=8..14, PD=15..22, so UNO labels must use these linear MCU pins.
export const D_PINS_LOW = [15, 16, 17, 18, 19, 20, 21, 22];
export const D_PINS_HIGH = [0, 1, 2, 3, 4, 5];
export const A_PINS = [8, 9, 10, 11, 12, 13];

export const XIAO_2040_PINS: Pick<BoardConfig, "leftPins" | "rightPins"> = {
  leftPins: [
    { pin: 1, label: "D0/A0", color: "adc", gpio: 26 },
    { pin: 2, label: "D1/A1", color: "adc", gpio: 27 },
    { pin: 3, label: "D2/A2", color: "adc", gpio: 28 },
    { pin: 4, label: "D3/A3", color: "adc", gpio: 29 },
    { pin: 5, label: "D4/SDA", color: "i2c", gpio: 6 },
    { pin: 6, label: "D5/SCL", color: "i2c", gpio: 7 },
    { pin: 7, label: "D6/TX", color: "uart", gpio: 0 },
  ],
  rightPins: [
    { pin: 14, label: "5V", color: "pwr" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 12, label: "3V3", color: "pwr" },
    { pin: 11, label: "D10/MOSI", color: "spi", gpio: 3 },
    { pin: 10, label: "D9/MISO", color: "spi", gpio: 4 },
    { pin: 9, label: "D8/SCK", color: "spi", gpio: 2 },
    { pin: 8, label: "D7/RX", color: "uart", gpio: 1 },
  ],
};

export const XIAO_2350_PINS: Pick<BoardConfig, "leftPins" | "rightPins"> = {
  leftPins: [
    { pin: 1, label: "D0/A0", color: "adc", gpio: 26 },
    { pin: 2, label: "D1/A1", color: "adc", gpio: 27 },
    { pin: 3, label: "D2/A2", color: "adc", gpio: 28 },
    { pin: 4, label: "D3", color: "gpio", gpio: 5 },
    { pin: 5, label: "D4/SDA", color: "i2c", gpio: 6 },
    { pin: 6, label: "D5/SCL", color: "i2c", gpio: 7 },
    { pin: 7, label: "D6/TX", color: "uart", gpio: 0 },
  ],
  rightPins: [
    { pin: 14, label: "5V", color: "pwr" },
    { pin: 13, label: "GND", color: "gnd" },
    { pin: 12, label: "3V3", color: "pwr" },
    { pin: 11, label: "D10/MOSI", color: "spi", gpio: 3 },
    { pin: 10, label: "D9/MISO", color: "spi", gpio: 4 },
    { pin: 9, label: "D8/SCK", color: "spi", gpio: 2 },
    { pin: 8, label: "D7/RX", color: "uart", gpio: 1 },
  ],
};
