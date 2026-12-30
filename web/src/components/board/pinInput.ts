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
  onDrive: (pin: number, level: DriveLevel) => void;
  caps?: InputCapabilities;
  onReset?: () => void;
  onButton?: (name: string, pressed: boolean) => void;
}

export const NucleoInputs = createContext<BoardInputProps | undefined>(undefined);

export function nextDrive(level: "high" | "low" | undefined): DriveLevel {
  return level === "high" ? "low" : level === "low" ? "release" : "high";
}
export function pinAriaLabel(label: string, level: "high" | "low" | undefined): string {
  return `${label}: ${level ? `driven ${level}` : "released"}. Activate to ${level === "low" ? "release" : `drive ${nextDrive(level)}`}`;
}
export function pinEnabled(input: BoardInputProps | undefined, pin: number | undefined): boolean {
  return !!input && pin !== undefined && (!input.caps || canDriveGpio(input.caps, pin));
}
export function pinTitle(input: BoardInputProps | undefined, pin: number | undefined, label: string): string | undefined {
  if (!pinEnabled(input, pin) || !input || pin === undefined) return undefined;
  return input.enabled ? pinAriaLabel(label, input.driven.get(pin)) : input.disabledReason ?? pinAriaLabel(label, input.driven.get(pin));
}
export function pinHandlers(input: BoardInputProps, pin: number) {
  const activate = () => { if (input.enabled && !input.pending?.has(pin)) input.onDrive(pin, nextDrive(input.driven.get(pin))); };
  return {
    onClick: activate,
    onKeyDown: (event: KeyboardEvent<SVGGElement>) => {
      if (event.key !== " " && event.key !== "Enter") return;
      event.preventDefault();
      // A held key auto-repeats keydown; one press must apply one input.
      if (!event.repeat) activate();
    },
  };
}

export function pinButtonProps(input: BoardInputProps | undefined, pin: number | undefined, label: string) {
  if (!pinEnabled(input, pin) || !input || pin === undefined) return {};
  return {
    role: "button" as const,
    tabIndex: input.enabled ? 0 : -1,
    "aria-label": pinAriaLabel(label, input.driven.get(pin)),
    "aria-disabled": !input.enabled,
    ...pinHandlers(input, pin),
  };
}
