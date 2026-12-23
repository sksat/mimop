export interface HeaderPosition {
  pin: number;
  label: string;
  pad?: string;
  gpio?: number;
}

// Odd/even pairs in physical order, viewed from above (UM2407 Rev 6 Figure 16).
function header(rows: string): HeaderPosition[] {
  return rows.trim().split(/\s+/).map((entry, index) => {
    const [label, signal] = entry.split("/");
    const pad = signal ?? (/^P[A-H]\d+$/.test(label) ? label : undefined);
    const gpio = pad && /^P[A-D]/.test(pad)
      ? "ABCD".indexOf(pad[1]) * 16 + Number(pad.slice(2)) : undefined;
    return { pin: index + 1, label, pad, gpio };
  });
}

export const connectors = {
  // UM2407 Rev 6 Table 18. Table 14 and Figure 16 resolve footnote 3:
  // SB33 OFF / SB35 ON selects PB5 for D11, sharing D22. PA7 is the alternate.
  CN7: header(`
    D16/PC6 D15/PB8   D17/PB15 D14/PB9   D18/PB13 VREFP   D19/PB12 GND
    D20/PA15 D13/PA5  D21/PC7 D12/PA6    D22/PB5 D11/PB5  D23/PB3 D10/PD14
    D24/PA4 D9/PD15   D25/PB4 D8/PF3
  `),
  // UM2407 Rev 6 Table 19
  CN8: header(`
    NC D43/PC8   IOREF D44/PC9   NRST D45/PC10  3V3 D46/PC11
    5V D47/PC12  GND D48/PD2     GND D49/PG2    VIN D50/PG3
  `),
  // UM2407 Rev 6 Table 20. A4/A5 use the ADC bridges as shipped.
  CN9: header(`
    A0/PA3 D51/PD7   A1/PC0 D52/PD6   A2/PC3 D53/PD5    A3/PB1 D54/PD4
    A4/PC2 D55/PD3   A5/PF10 GND      D72/PB2 D56/PE2   D71/PE9 D57/PE4
    D70/PF2 D58/PE5  D69/PF1 D59/PE6  D68/PF0 D60/PE3   GND D61/PF8
    D67/PD0 D62/PF7  D66/PD1 D63/PF9  D65/PG0 D64/PG1
  `),
  // UM2407 Rev 6 Table 21
  CN10: header(`
    AVDD D7/PG12     AGND D6/PE9      GND D5/PE11       A6/PF4 D4/PE14
    A7/PF5 D3/PE13   A8/PF6 D2/PG14   D26/PG6 D1/PB6    D27/PB2 D0/PB7
    GND D42/PE8      D28/PD13 D41/PE7 D29/PD12 GND      D30/PD11 D40/PE10
    D31/PE2 D39/PE12 GND D38/PE6      D32/PA0 D37/PE15  D33/PB0 D36/PB10
    D34/PE0 D35/PB11
  `),
  // UM2407 Rev 6 Table 22
  CN11: header(`
    PC10 PC11  PC12 PD2  3V3_VDD 5V_EXT  BOOT0 GND  PF6 NC
    PF7 IOREF  PA13 NRST PA14 3V3        PA15 5V    GND GND
    PB7 GND    PC13 VIN  PC14 NC         PC15 PA0   PH0 PA1
    PH1 PA4    VBAT PB0  PC2 PC1         PC3 PC0    PD4 PD3
    PD5 PG2    PD6 PG3   PD7 PE2         PE3 PE4    GND PE5
    PF1 PF2    PF0 PF8   PD1 PF9         PD0 PG1    PG0 GND
    PE1 PE6    PG9 PG15  PG12 PG10       NC PG13    PD9 PG11
  `),
  CN12: header(`
    PC9 PC8    PB8 PC6   PB9 PC5   VREFP 5V_USB_STLK  GND PD8
    PA5 PA12   PA6 PA11  PA7 PB12  PB6 PB11           PC7 GND
    PA9 PB2    PA8 PB1   PB10 PB15 PB4 PB14           PB5 PB13
    PB3 AGND   PA10 PC4  PA2 PF5   PA3 PF4            GND PE8
    PD13 PF10  PD12 PE7  PD11 PD14 PE10 PD15          PE12 PF14
    PE14 PE9   PE15 GND  PE13 PE11 PF13 PF3           PF12 PF15
    PG14 PF11  GND PE0   PD10 PG8  PG7 PG5            PG4 PG6
  `),
};

// UM2407 Rev 6 Table 14, default solder bridges on MB1364.
export const NUCLEO144 = {
  boardName: "ST Nucleo-H743ZI2",
  mcuName: "STM32H743ZI",
  coreName: "Cortex-M7",
  buttonGpio: 45,
  adcChannelGpio: [],
  bonded: (pin: number) => Number.isInteger(pin) && pin >= 0 && pin < 64,
  // Prefer the lower Zio number on shared pads (D11/D22 and D27/D72).
  padLabels: Object.fromEntries(
    [connectors.CN7, connectors.CN8, connectors.CN9, connectors.CN10].flat()
      .filter(p => p.gpio !== undefined)
      .sort((a, b) => Number(b.label.slice(1)) - Number(a.label.slice(1)))
      .map(p => [p.gpio, p.label]),
  ),
  vcp: { uart: 0, peripheral: "USART3", tx: "PD8", rx: "PD9" },
  leds: [
    { label: "LD1", pad: "PB0", color: "green", activeHigh: true },
    { label: "LD2", pad: "PE1", color: "yellow", activeHigh: true },
    { label: "LD3", pad: "PB14", color: "red", activeHigh: true },
  ],
} as const;

export const MB1364 = {
  "nucleo-h743zi2": NUCLEO144,
  "nucleo-h753zi": { ...NUCLEO144, boardName: "ST Nucleo-H753ZI", mcuName: "STM32H753ZI" },
} as const;
