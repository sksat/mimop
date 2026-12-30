import { createContext } from "react";
import type { KeyboardEvent } from "react";
import type { InputCapabilities } from "../../recording/types";
import { canDriveGpio } from "../../recording/types";

export type DriveLevel = "high" | "low" | "release";
export interface BoardInputProps {
  enabled: boolean;
  driven: Map<number, "high" | "low">;
  analog?: Map<number, number>;
  analogByPin?: Map<number, number>;
  analogPins?: Set<number>;
  onAnalog?: (channel: number, millivolts: number) => void;
  pending?: Map<number, DriveLevel>;
  pendingAnalog?: Map<number, number>;
  disabledReason?: string;
  onOpen?: (pin: number, label: string, anchor: SVGGElement) => void;
  onDrive: (pin: number, level: DriveLevel) => void;
  caps?: InputCapabilities;
  usbCable?: boolean;
  onUsbCable?: (plugged: boolean) => void;
  onReset?: () => void;
  onButton?: (name: string, pressed: boolean) => void;
}

export const NucleoInputs = createContext<BoardInputProps | undefined>(undefined);

export function pinEnabled(input: BoardInputProps | undefined, pin: number | undefined): boolean {
  return !!input && pin !== undefined && (!input.caps || canDriveGpio(input.caps, pin));
}

function hasInputs(input: BoardInputProps, pin: number, analogOnly: boolean) {
  return !!input.analogPins?.has(pin) || (!analogOnly && pinEnabled(input, pin));
}

function pinName(input: BoardInputProps, pin: number, label: string, analogOnly: boolean) {
  const level = input.driven.get(pin);
  const mv = input.analogByPin?.get(pin);
  const drive = analogOnly || !pinEnabled(input, pin) ? "analog input" : level ? `driven ${level}` : "released";
  return `${label}: ${drive}${analogOnly || mv === undefined ? "" : `, ${mv / 1000} V`}. ${input.enabled ? "Open inputs" : input.disabledReason ?? "Unavailable"}`;
}

export function pinTitle(input: BoardInputProps | undefined, pin: number | undefined, label: string, analogOnly = false) {
  if (!input || pin === undefined || !hasInputs(input, pin, analogOnly)) return undefined;
  return pinName(input, pin, label, analogOnly);
}

export function pinButtonProps(input: BoardInputProps | undefined, pin: number | undefined, label: string, analogOnly = false) {
  if (!input || pin === undefined || !hasInputs(input, pin, analogOnly)) return {};
  const activate = ({ currentTarget }: { currentTarget: SVGGElement }) => {
    if (input.enabled) input.onOpen?.(pin, label, currentTarget);
  };
  return {
    role: "button" as const,
    tabIndex: input.enabled ? 0 : -1,
    "data-gpio": pin,
    "data-pin-name-full": label,
    "aria-label": pinName(input, pin, label, analogOnly),
    "aria-haspopup": "dialog" as const,
    "aria-disabled": !input.enabled,
    "aria-description": input.disabledReason,
    onClick: activate,
    onKeyDown: (event: KeyboardEvent<SVGGElement>) => {
      if (event.key !== " " && event.key !== "Enter") return;
      event.preventDefault();
      if (!event.repeat) activate(event);
    },
  };
}
