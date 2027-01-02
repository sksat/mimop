import { createContext } from "react";
import type { KeyboardEvent } from "react";

export interface BoardInput {
  enabled: boolean;
  pendingReset?: boolean;
  disabledReason?: string;
  driven?: ReadonlyMap<number, "high" | "low">;
  analogByPin?: ReadonlyMap<number, number>;
  analogPins?: ReadonlySet<number>;
  pins?: ReadonlySet<number>;
  onPin?: (pin: number, label: string, anchor: SVGGElement) => void;
  buttons?: readonly string[];
  onButton?: (name: string, pressed: boolean) => void;
  usbCable?: boolean;
  onUsbCable?: (plugged: boolean) => void;
  onReset?: () => void;
  /** Resets the chip with BOOTSEL held. */
  onBootsel?: () => void;
}

export const NucleoInputs = createContext<BoardInput | undefined>(undefined);

export function pinEnabled(input: BoardInput | undefined, pin: number | undefined): boolean {
  return !!input && pin !== undefined && (!input.pins || input.pins.has(pin));
}

function hasInputs(input: BoardInput, pin: number, analogOnly: boolean) {
  return !!input.onPin && (input.analogPins?.has(pin) || (!analogOnly && pinEnabled(input, pin)));
}

function pinName(input: BoardInput, pin: number, label: string, analogOnly: boolean) {
  const level = input.driven?.get(pin);
  const mv = input.analogByPin?.get(pin);
  const drive = analogOnly || !pinEnabled(input, pin) ? "analog input" : level ? `driven ${level}` : "released";
  return `${label}: ${drive}${analogOnly || mv === undefined ? "" : `, ${mv / 1000} V`}. ${input.enabled ? "Open inputs" : input.disabledReason ?? "Unavailable"}`;
}

export function pinTitle(input: BoardInput | undefined, pin: number | undefined, label: string, analogOnly = false) {
  if (!input || pin === undefined || !hasInputs(input, pin, analogOnly)) return undefined;
  return pinName(input, pin, label, analogOnly);
}

export function pinButtonProps(input: BoardInput | undefined, pin: number | undefined, label: string, analogOnly = false) {
  if (!input || pin === undefined || !hasInputs(input, pin, analogOnly)) return {};
  const activate = ({ currentTarget }: { currentTarget: SVGGElement }) => {
    if (input.enabled) input.onPin?.(pin, label, currentTarget);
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
