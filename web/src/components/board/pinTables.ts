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

// UM1724 Arduino connector tables; GPIO numbers follow PA=0, PB=16, PC=32.
export const NUCLEO_F411RE_PINS: Pick<BoardConfig, "leftPins" | "rightPins"> = {
  leftPins: [
    { pin: 1, label: "NC", color: "pwr" },
    { pin: 2, label: "IOREF", color: "pwr" },
    { pin: 3, label: "RESET", color: "pwr" },
    { pin: 4, label: "3V3", color: "pwr" },
    { pin: 5, label: "5V", color: "pwr" },
    { pin: 6, label: "GND", color: "gnd" },
    { pin: 7, label: "GND", color: "gnd" },
    { pin: 8, label: "VIN", color: "pwr" },
    { pin: 1, label: "A0", color: "adc", gpio: 0 },
    { pin: 2, label: "A1", color: "adc", gpio: 1 },
    { pin: 3, label: "A2", color: "adc", gpio: 4 },
    { pin: 4, label: "A3", color: "adc", gpio: 16 },
    { pin: 5, label: "A4", color: "adc", gpio: 33 },
    { pin: 6, label: "A5", color: "adc", gpio: 32 },
  ],
  rightPins: [
    { pin: 10, label: "D15", color: "i2c", gpio: 24 },
    { pin: 9, label: "D14", color: "i2c", gpio: 25 },
    { pin: 8, label: "AVDD", color: "pwr" },
    { pin: 7, label: "GND", color: "gnd" },
    { pin: 6, label: "D13", color: "spi", gpio: 5 },
    { pin: 5, label: "D12", color: "spi", gpio: 6 },
    { pin: 4, label: "D11", color: "spi", gpio: 7 },
    { pin: 3, label: "D10", color: "spi", gpio: 22 },
    { pin: 2, label: "D9", color: "gpio", gpio: 39 },
    { pin: 1, label: "D8", color: "gpio", gpio: 9 },
    { pin: 8, label: "D7", color: "gpio", gpio: 8 },
    { pin: 7, label: "D6", color: "gpio", gpio: 26 },
    { pin: 6, label: "D5", color: "gpio", gpio: 20 },
    { pin: 5, label: "D4", color: "gpio", gpio: 21 },
    { pin: 4, label: "D3", color: "gpio", gpio: 19 },
    { pin: 3, label: "D2", color: "gpio", gpio: 10 },
    // UM1724: stock SB62/SB63 are open and SB13/SB14 connect PA2/PA3 to ST-LINK VCP.
    { pin: 2, label: "D1 (NC)", color: "uart" },
    { pin: 1, label: "D0 (NC)", color: "uart" },
  ],
};
