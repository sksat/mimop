import { canDriveGpio, type InputCapabilities } from "../../recording/types";
import type { BoardInput, BoardState } from "@sksat/mimop-component-view";
import type { GpioSnapshot, LedRgb } from "../../session/protocol";

export function drawingState({ ledOn, ledMask, ledRgb, gpio }: {
  ledOn?: boolean; ledMask?: number; ledRgb?: LedRgb; gpio?: GpioSnapshot;
}): BoardState {
  return { ledOn, ledMask, ledRgb, gpio };
}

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
  onDrive: (pin: number, level: DriveLevel) => void;
  caps?: InputCapabilities;
  usbCable?: boolean;
  onUsbCable?: (plugged: boolean) => void;
  onReset?: () => void;
  onBootsel?: () => void;
  heldPins?: readonly string[];
  onButton?: (name: string, pressed: boolean) => void;
}

export function drawingInput(input: BoardInputProps, onPin: BoardInput["onPin"]): BoardInput {
  const { enabled, disabledReason, driven, analogPins, analogByPin, caps, usbCable, onUsbCable, onReset, onBootsel, onButton, heldPins } = input;
  return {
    enabled, disabledReason, driven, analogPins, analogByPin, onPin, onButton, usbCable,
    pins: caps && new Set(Array.from({ length: 128 }, (_, i) => i).filter(pin => canDriveGpio(caps, pin))),
    pendingReset: !caps,
    buttons: caps?.buttons,
    onUsbCable: caps?.usb ? onUsbCable : undefined,
    onReset: caps?.reset ? onReset : undefined,
    onBootsel,
    heldPins,
  };
}

export function pinEnabled(input: BoardInputProps | undefined, pin: number | undefined): boolean {
  return !!input && pin !== undefined && (!input.caps || canDriveGpio(input.caps, pin));
}
