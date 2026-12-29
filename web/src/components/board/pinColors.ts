export type PinColor = "gpio" | "gnd" | "pwr" | "adc" | "sys" | "debug" | "nc" | "spi" | "i2c" | "uart";

export const PIN_COLORS: Record<PinColor, string> = {
  gpio: "#80bc49", gnd: "#363a44", pwr: "#e73333", adc: "#f5adae",
  sys: "#f9ea32", debug: "#ea8326", nc: "#cdcccc", spi: "#6b8e4e", i2c: "#888",
  uart: "#4a9bd9",
};

export const PIN_TEXT_COLORS: Record<PinColor, string> = {
  gpio: "#111", gnd: "#fff", pwr: "#000", adc: "#222",
  sys: "#222", debug: "#222", nc: "#222", spi: "#111", i2c: "#111",
  uart: "#111",
};

export const PIN_NUMBER_COLORS = { box: "#cdcccc", text: "#222" };
