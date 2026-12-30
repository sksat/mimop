export type PinColor = "gpio" | "gnd" | "pwr" | "adc" | "sys" | "debug" | "nc" | "spi" | "i2c" | "uart";

/** The legend colors of the official Raspberry Pi Pico pinout. */
export const PIN_COLORS: Record<PinColor, string> = {
  gpio: "#7ac943", gnd: "#363a44", pwr: "#e73333", adc: "#427f21",
  sys: "#f6adad", debug: "#ea8326", nc: "#cdcccc", spi: "#d83a94", i2c: "#439ed6",
  uart: "#9d89ce",
};

export const PIN_TEXT_COLORS: Record<PinColor, string> = {
  gpio: "#111", gnd: "#fff", pwr: "#000", adc: "#fff",
  sys: "#222", debug: "#222", nc: "#222", spi: "#000", i2c: "#111",
  uart: "#111",
};

export const PIN_NUMBER_COLORS = { box: "#cdcccc", text: "#222" };
