import type { BoardId as Board } from "./catalog";
import type { Stm32Profile } from "./boardProfile";
import { header, type HeaderPosition } from "./nucleoHeaders.ts";
import { NUCLEO_MB1136_PINS, NUCLEO_MB1360_PINS } from "./pinTables.ts";

export interface Nucleo64Profile extends Stm32Profile {
  pins: NonNullable<Stm32Profile["pins"]>;
  pcb: "MB1136" | "MB1360";
  silkscreen: string;
  mcuName: string;
  coreName: string;
  ledLabel: string;
  usbLabel: string;
  buttonGpio: number;
  arduinoAdcChannels: readonly number[];
  morpho: { CN7: HeaderPosition[]; CN10: HeaderPosition[] };
}

const MB1136_CN7 = header(`
  PC10 PC11  PC12 PD2  VDD E5V   BOOT0 GND  NC NC
  NC IOREF   PA13 NRST PA14 3V3  PA15 5V    GND GND
  PB7 GND    PC13 VIN  PC14 NC   PC15 PA0   PH0 PA1
  PH1 PA4    VBAT PB0  PC2 PC1   PC3 PC0
`);
const mb1136Cn10 = (pin18: string) => header(`
  PC9 PC8    PB8 PC6   PB9 PC5   AVDD U5V   GND NC
  PA5 PA12   PA6 PA11  PA7 PB12  PB6 ${pin18}  PC7 GND
  PA9 PB2    PA8 PB1   PB10 PB15 PB4 PB14   PB5 PB13
  PB3 AGND   PA10 PC4  PA2 NC    PA3 NC
`);

const mb1136 = {
  pcb: "MB1136",
  coreName: "Cortex-M4F",
  ledLabel: "LD2",
  usbLabel: "ST-LINK mini-USB",
  pins: NUCLEO_MB1136_PINS,
  buttonGpio: 45,
  // UM1724 Rev 17 Table 29
  morpho: { CN7: MB1136_CN7, CN10: mb1136Cn10("NC") },
  adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 32, 33, 34, 35, 36, 37],
  arduinoAdcChannels: [0, 1, 4, 8, 11, 10],
  bonded(pin: number) {
    // F411RE and F446RE LQFP64 lack PB11 and bond only PD2 on port D.
    return Number.isInteger(pin) && pin >= 0 && ((pin < 48 && pin !== 27) || pin === 50 || pin === 112 || pin === 113);
  },
} as const;

export const NUCLEO64_PROFILES = {
  "nucleo-f411re": {
    ...mb1136,
    boardName: "ST Nucleo-F411RE",
    silkscreen: "NUCLEO-F411RE",
    mcuName: "STM32F411RE",
  },
  "nucleo-f446re": {
    ...mb1136,
    boardName: "ST Nucleo-F446RE",
    silkscreen: "NUCLEO-F446RE",
    mcuName: "STM32F446RE",
  },
  "nucleo-l476rg": {
    ...mb1136,
    boardName: "ST Nucleo-L476RG",
    silkscreen: "NUCLEO-L476RG",
    mcuName: "STM32L476RG",
    // UM1724 Rev 17 Table 32
    morpho: { CN7: MB1136_CN7, CN10: mb1136Cn10("PB11") },
    adcChannelGpio: [undefined, 32, 33, 34, 35, 0, 1, 2, 3, 4, 5, 6, 7, 36, 37, 16, 17],
    arduinoAdcChannels: [5, 6, 9, 15, 2, 1],
    bonded(pin) {
      return Number.isInteger(pin) && pin >= 0 && (pin < 48 || pin === 50 || pin === 112 || pin === 113);
    },
  },
  "nucleo-g071rb": {
    pcb: "MB1360",
    boardName: "ST Nucleo-G071RB",
    silkscreen: "NUCLEO-G071RB",
    mcuName: "STM32G071RB",
    coreName: "Cortex-M0+",
    ledLabel: "LD4",
    usbLabel: "ST-LINK USB",
    pins: NUCLEO_MB1360_PINS,
    // UM2324 Rev 5 Figure 17
    morpho: {
      CN7: header(`
        PC10 PC11  PC12 PD2  VDD E5V   PA14 GND   PD0 PD1
        PD3 IOREF  PA13 NRST PD4 3V3   PA15 5V    GND GND
        PB7 GND    PC13 VIN  PC14 PD5  PC15 PA0   PF0 PA1
        PF1 PA4    VBAT PB1  PC2 PB11  PC3 PB12
      `),
      CN10: header(`
        PC9 PC8    PB8 PC6   PB9 PA3   AVDD 5V_CHG  GND PD6
        PA5 PA12   PA6 PA11  PA7 PC1   PB0 PC0      PC7 GND
        PA9 PB2    PA8 PB6   PB14 PB15 PB4 PB10     PB5 PB13
        PB3 AGND   PA10 PA2  PC4 PD8   PC5 PD9
      `),
    },
    buttonGpio: 45,
    // DS12232: IN12–14 are internal channels.
    adcChannelGpio: [0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 26, undefined, undefined, undefined, 27, 28, 36, 37],
    arduinoAdcChannels: [0, 1, 4, 9, 15, 16],
    bonded(pin) {
      return Number.isInteger(pin) && pin >= 0 && (pin < 55 || pin === 56 || pin === 57 || (pin>=80 && pin<=82));
    },
  },
} satisfies Record<string, Nucleo64Profile>;

/** The six headers. A morpho pin that is also on an Arduino header takes the Arduino name. */
export function nucleo64Headers({ pins: { leftPins, rightPins }, morpho }: Nucleo64Profile) {
  const arduino = new Map([...leftPins, ...rightPins].flatMap((p) => p.gpio === undefined ? [] : [[p.gpio, p] as const]));
  const named = (p: HeaderPosition) => ({ ...p, ...(p.gpio === undefined ? undefined : arduino.get(p.gpio)), pin: p.pin });
  return {
    CN7: morpho.CN7.map(named), CN10: morpho.CN10.map(named),
    CN6: leftPins.slice(0, 8), CN8: leftPins.slice(8),
    CN5: rightPins.slice(0, 10), CN9: rightPins.slice(10),
  };
}

export function nucleo64Profile(board: Board): Nucleo64Profile | undefined {
  const profiles: Partial<Record<Board, Nucleo64Profile>> = NUCLEO64_PROFILES;
  return profiles[board];
}
