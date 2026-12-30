import type { BoardConfig } from "./Renderer";

// AVR GPIO snapshots use PB=0..7, PC=8..14, PD=15..22, so UNO labels must use these linear MCU pins.
export const D_PINS_LOW = [15, 16, 17, 18, 19, 20, 21, 22];
export const D_PINS_HIGH = [0, 1, 2, 3, 4, 5];
export const A_PINS = [8, 9, 10, 11, 12, 13];

/** Power, analog and digital headers of the UNO, from the USB end down. SDA and SCL are the pins of A4 and A5. */
export const UNO_PINS: Pick<BoardConfig, "leftPins" | "rightPins"> = {
  leftPins: [
    { pin: 0, label: "NC", color: "nc" },
    { pin: 0, label: "IOREF", color: "pwr" },
    { pin: 0, label: "RESET", color: "sys" },
    { pin: 0, label: "3V3", color: "pwr" },
    { pin: 0, label: "5V", color: "pwr" },
    { pin: 0, label: "GND", color: "gnd" },
    { pin: 0, label: "GND", color: "gnd" },
    { pin: 0, label: "VIN", color: "pwr" },
    ...A_PINS.map((gpio, i) => ({ pin: 0, label: ["A0", "A1", "A2", "A3", "A4/SDA", "A5/SCL"][i], color: "adc" as const, gpio })),
  ],
  rightPins: [
    { pin: 0, label: "SCL", color: "i2c", gpio: A_PINS[5] },
    { pin: 0, label: "SDA", color: "i2c", gpio: A_PINS[4] },
    { pin: 0, label: "AREF", color: "adc" },
    { pin: 0, label: "GND", color: "gnd" },
    { pin: 0, label: "D13/SCK", color: "spi", gpio: D_PINS_HIGH[5] },
    { pin: 0, label: "D12/MISO", color: "spi", gpio: D_PINS_HIGH[4] },
    { pin: 0, label: "D11/MOSI", color: "spi", gpio: D_PINS_HIGH[3] },
    { pin: 0, label: "D10/SS", color: "spi", gpio: D_PINS_HIGH[2] },
    { pin: 0, label: "D9", color: "gpio", gpio: D_PINS_HIGH[1] },
    { pin: 0, label: "D8", color: "gpio", gpio: D_PINS_HIGH[0] },
    ...D_PINS_LOW.map((gpio, i) => ({
      pin: 0, label: ["D0/RX", "D1/TX"][i] ?? `D${i}`, color: i < 2 ? "uart" as const : "gpio" as const, gpio,
    })).reverse(),
  ],
};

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

type NucleoPins = Pick<BoardConfig, "leftPins" | "rightPins">;

function nucleoPins({ a3, a4, a5, d10, d6, uart }: {
  a3: number;
  a4: number;
  a5: number;
  d10: number;
  d6: number;
  uart: NucleoPins["rightPins"];
}): NucleoPins {
  return {
    leftPins: [
      { pin: 1, label: "NC", color: "nc" },
      { pin: 2, label: "IOREF", color: "pwr" },
      { pin: 3, label: "NRST", color: "sys" },
      { pin: 4, label: "3V3", color: "pwr" },
      { pin: 5, label: "5V", color: "pwr" },
      { pin: 6, label: "GND", color: "gnd" },
      { pin: 7, label: "GND", color: "gnd" },
      { pin: 8, label: "VIN", color: "pwr" },
      { pin: 1, label: "A0", color: "adc", gpio: 0 },
      { pin: 2, label: "A1", color: "adc", gpio: 1 },
      { pin: 3, label: "A2", color: "adc", gpio: 4 },
      { pin: 4, label: "A3", color: "adc", gpio: a3 },
      { pin: 5, label: "A4", color: "adc", gpio: a4 },
      { pin: 6, label: "A5", color: "adc", gpio: a5 },
    ],
    rightPins: [
      { pin: 10, label: "D15", color: "i2c", gpio: 24 },
      { pin: 9, label: "D14", color: "i2c", gpio: 25 },
      { pin: 8, label: "AVDD", color: "pwr" },
      { pin: 7, label: "GND", color: "gnd" },
      { pin: 6, label: "D13", color: "spi", gpio: 5 },
      { pin: 5, label: "D12", color: "spi", gpio: 6 },
      { pin: 4, label: "D11", color: "spi", gpio: 7 },
      { pin: 3, label: "D10", color: "spi", gpio: d10 },
      { pin: 2, label: "D9", color: "gpio", gpio: 39 },
      { pin: 1, label: "D8", color: "gpio", gpio: 9 },
      { pin: 8, label: "D7", color: "gpio", gpio: 8 },
      { pin: 7, label: "D6", color: "gpio", gpio: d6 },
      { pin: 6, label: "D5", color: "gpio", gpio: 20 },
      { pin: 5, label: "D4", color: "gpio", gpio: 21 },
      { pin: 4, label: "D3", color: "gpio", gpio: 19 },
      { pin: 3, label: "D2", color: "gpio", gpio: 10 },
      ...uart,
    ],
  };
}

// UM1724: stock SB62/SB63 are open and SB13/SB14 connect PA2/PA3 to ST-LINK VCP.
export const NUCLEO_MB1136_PINS = nucleoPins({
  a3: 16, a4: 33, a5: 32, d10: 22, d6: 26,
  uart: [
    { pin: 2, label: "D1 (NC)", color: "nc" },
    { pin: 1, label: "D0 (NC)", color: "nc" },
  ],
});

// UM2324: LPUART1 on PC4/PC5 is independent of the USART2 VCP.
export const NUCLEO_MB1360_PINS = nucleoPins({
  a3: 17, a4: 27, a5: 28, d10: 16, d6: 30,
  uart: [
    { pin: 2, label: "D1", color: "uart", gpio: 36 },
    { pin: 1, label: "D0", color: "uart", gpio: 37 },
  ],
});

// XIAO header order, using the board crate's PA0, PB0, PC0 bases of 0, 16, 32.
export const XIAO_CH32_PINS: Pick<BoardConfig, "leftPins" | "rightPins"> = {
  leftPins: XIAO_2350_PINS.leftPins.map((pin, i) => i === 3
    ? { ...pin, label: "D3/A3", color: "adc", gpio: 3 }
    : { ...pin, gpio: [0, 1, 2, 3, 51, 50, 26][i] }),
  rightPins: XIAO_2350_PINS.rightPins.map((pin, i) => i < 3
    ? pin : { ...pin, gpio: [7, 6, 5, 27][i - 3] }),
};
