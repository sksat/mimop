import { useCallback, useMemo } from "react";
import type { useEmulatorWorker } from "../../hooks/useEmulatorWorker";
import { analogLevels, drivenPins, initialRecording } from "../../recording/log";
import type { Board } from "../../wasm";
import { analogByPin, analogPins } from "./adcInput";
import type { BoardInputProps } from "./adapter";

/** What the pins and buttons of a board drawing do in this session. */
export function useBoardInput(board: Board, emu: ReturnType<typeof useEmulatorWorker>, scenarioBusy = false) {
  const denied = emu.restrictions ?? {};
  const recordingAnalog = emu.recording?.analog;
  const analog = useMemo(() => analogLevels({ analog: recordingAnalog ?? {} }), [recordingAnalog]);
  const appliedAnalogByPin = useMemo(() => analogByPin(board, emu.inputCaps, analog), [board, emu.inputCaps, analog]);
  const sendBoardInput = emu.sendBoardInput;
  const onButton = useCallback((name: string, pressed: boolean) => {
    sendBoardInput({ kind: "button", name, pressed });
  }, [sendBoardInput]);
  const boardInput: BoardInputProps = {
    enabled: !denied.input && emu.wasmReady && !scenarioBusy,
    disabledReason: denied.input ?? (scenarioBusy ? "Pins are locked while a scenario runs" : !emu.wasmReady ? "Wait for the emulator to load" : undefined),
    driven: drivenPins(emu.recording ?? initialRecording()),
    analog,
    analogByPin: appliedAnalogByPin,
    analogPins: analogPins(board, emu.inputCaps),
    pending: emu.pendingDrives,
    pendingAnalog: emu.pendingAnalog,
    caps: emu.inputCaps,
    usbCable: emu.usb?.cable,
    onUsbCable: plugged => emu.sendUsb({ type: "usb_cable", plugged }),
    onDrive: (pin, level) => emu.sendBoardInput({ kind: "gpio", pin, level }),
    onAnalog: (channel, millivolts) => emu.sendBoardInput({ kind: "adc", channel, millivolts }),
    onReset: () => emu.sendBoardInput({ kind: "reset" }),
    onButton,
    heldPins: emu.heldPins,
    onBootsel: emu.loaded && emu.inputCaps?.buttons.includes("bootsel") ? () => {
      onButton("bootsel", true);
      sendBoardInput({ kind: "reset" });
      onButton("bootsel", false);
    } : undefined,
  };
  return { boardInput, onButton };
}
