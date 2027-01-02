export interface GpioState {
  /** Red, green and blue of each addressable LED on the board. */
  pixels?: number[];
  upper?: number[];
  upperEnable?: number[];
  pinCount: number;
  outputLo: number;
  outputHi?: number;
  outputEnableLo: number;
  outputEnableHi?: number;
}

export interface LedRgb {
  r: boolean;
  g: boolean;
  b: boolean;
}

export function readPinState(
  gpio: GpioState | undefined,
  gpioNum: number | undefined,
): { out: boolean; oe: boolean } {
  if (gpio === undefined || gpioNum === undefined) return { out: false, oe: false };
  if (gpioNum >= gpio.pinCount) return { out: false, oe: false };
  if (gpioNum >= 64) {
    const word=(gpioNum>>5)-2;
    const bit=1<<(gpioNum%32);
    return {out:!!((gpio.upper?.[word]??0)&bit),oe:!!((gpio.upperEnable?.[word]??0)&bit)};
  }
  if (gpioNum < 32) {
    const bit = (1 << gpioNum) >>> 0;
    return {
      out: (gpio.outputLo & bit) !== 0,
      oe: (gpio.outputEnableLo & bit) !== 0,
    };
  }
  const bit = (1 << (gpioNum - 32)) >>> 0;
  return {
    out: ((gpio.outputHi ?? 0) & bit) !== 0,
    oe: ((gpio.outputEnableHi ?? 0) & bit) !== 0,
  };
}
