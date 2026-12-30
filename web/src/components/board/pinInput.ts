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
  onAnalog?: (channel: number, millivolts: number) => void;
  pending?: Map<number, DriveLevel>;
  pendingAnalog?: Map<number, number>;
  disabledReason?: string;
  onOpen?: (pin: number, label: string, anchor: SVGGElement) => void;
  onDrive: (pin: number, level: DriveLevel) => void;
  caps?: InputCapabilities;
  onReset?: () => void;
  onButton?: (name: string, pressed: boolean) => void;
}

export const NucleoInputs = createContext<BoardInputProps | undefined>(undefined);

export function pinEnabled(input: BoardInputProps | undefined, pin: number | undefined): boolean {
  return !!input && pin !== undefined && (!input.caps || canDriveGpio(input.caps, pin));
}

function pinName(input: BoardInputProps, pin: number, label: string) {
  const level = input.driven.get(pin);
  const mv = input.analogByPin?.get(pin);
  return `${label}: ${level ? `driven ${level}` : "released"}${mv === undefined ? "" : `, ${mv / 1000} V`}. ${input.enabled ? "Open inputs" : input.disabledReason ?? "Unavailable"}`;
}

export function pinTitle(input: BoardInputProps | undefined, pin: number | undefined, label: string) {
  if (!input || pin === undefined || !pinEnabled(input, pin)) return undefined;
  return pinName(input, pin, label);
}

export function pinButtonProps(input: BoardInputProps | undefined, pin: number | undefined, label: string) {
  if (!input || pin === undefined || !pinEnabled(input, pin)) return {};
  const activate = ({ currentTarget }: { currentTarget: SVGGElement }) => {
    if (input.enabled) input.onOpen?.(pin, label, currentTarget);
  };
  return {
    role: "button" as const,
    tabIndex: input.enabled ? 0 : -1,
    "data-gpio": pin,
    "data-pin-name-full": label,
    "aria-label": pinName(input, pin, label),
    "aria-haspopup": "dialog" as const,
    "aria-disabled": !input.enabled,
    onClick: activate,
    onKeyDown: (event: KeyboardEvent<SVGGElement>) => {
      if (event.key !== " " && event.key !== "Enter") return;
      event.preventDefault();
      if (!event.repeat) activate(event);
    },
  };
}
