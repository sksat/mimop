import { padProfiles } from "./generatedCatalog.ts";
import type { BoardId as Board } from "./catalog";
import type { Stm32Profile } from "./boardProfile";
import type { HeaderPosition } from "./nucleoHeaders.ts";
import * as pins from "./generatedPins.ts";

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

const mb1136 = {
  pcb: "MB1136",
  coreName: "Cortex-M4F",
  ledLabel: "LD2",
  usbLabel: "ST-LINK mini-USB",
  buttonGpio: 45,
} as const;

export const NUCLEO64_PROFILES = {
  "nucleo-f411re": {
    ...padProfiles["nucleo-f411re"],
    pins: pins.NUCLEO_F411RE_PINS, morpho: pins.NUCLEO_F411RE_HEADERS,
    ...mb1136,
    boardName: "ST Nucleo-F411RE",
    silkscreen: "NUCLEO-F411RE",
    mcuName: "STM32F411RE",
  },
  "nucleo-f446re": {
    ...padProfiles["nucleo-f446re"],
    pins: pins.NUCLEO_F446RE_PINS, morpho: pins.NUCLEO_F446RE_HEADERS,
    ...mb1136,
    boardName: "ST Nucleo-F446RE",
    silkscreen: "NUCLEO-F446RE",
    mcuName: "STM32F446RE",
  },
  "nucleo-l476rg": {
    ...padProfiles["nucleo-l476rg"],
    pins: pins.NUCLEO_L476RG_PINS, morpho: pins.NUCLEO_L476RG_HEADERS,
    ...mb1136,
    boardName: "ST Nucleo-L476RG",
    silkscreen: "NUCLEO-L476RG",
    mcuName: "STM32L476RG",
  },
  "nucleo-g071rb": {
    ...padProfiles["nucleo-g071rb"],
    pins: pins.NUCLEO_G071RB_PINS, morpho: pins.NUCLEO_G071RB_HEADERS,
    pcb: "MB1360",
    boardName: "ST Nucleo-G071RB",
    silkscreen: "NUCLEO-G071RB",
    mcuName: "STM32G071RB",
    coreName: "Cortex-M0+",
    ledLabel: "LD4",
    usbLabel: "ST-LINK USB",
    buttonGpio: 45,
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
