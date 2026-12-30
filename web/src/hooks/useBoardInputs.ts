import { decodeFrames, FrameLog } from "../ethernet/frames";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Board } from "../wasm";
import type { InputCapabilities } from "../recording/types";
import { initialRecording, recordingReducer } from "../recording/log";
import type { BoardInputAction } from "../session/protocol";
import type { DriveLevel } from "../components/board/pinInput";
import type { SessionCommand, EventPayload } from "../session/protocol";

export function useBoardInputs(board: Board, send: (command: SessionCommand) => void, allowed: (action: "input") => boolean) {
  const [inputCaps, setInputCaps] = useState<InputCapabilities | undefined>();
  const [recording, dispatchRecording] = useState(initialRecording);
  const [pendingDrives, setPendingDrives] = useState<Map<number, DriveLevel>>(() => new Map());
  const pendingDrivesRef = useRef(new Map<number, DriveLevel>());
  const [pendingAnalog, setPendingAnalog] = useState<Map<number, number>>(() => new Map());
  const pendingAnalogRef = useRef(new Map<number, number>());
  const [pendingEthernet, setPendingEthernet] = useState(false);
  const pendingCable = useRef<boolean | null>(null);
  const [log] = useState(() => new FrameLog());
  const [capture, setCapture] = useState(() => log.snapshot());
  const clearCapture = useCallback(() => {
    log.clear();
    setCapture(log.snapshot());
  }, [log]);
  const clearPendingDrives = useCallback(() => {
    pendingCable.current = null;
    setPendingEthernet(false);
    pendingDrivesRef.current.clear();
    pendingAnalogRef.current.clear();
    setPendingDrives(new Map());
    setPendingAnalog(new Map());
  }, []);
  const [recordingBoard, setRecordingBoard] = useState(board);
  const record = (event: Parameters<typeof recordingReducer>[1]) => dispatchRecording((state) => recordingReducer(state, event));

  useEffect(() => {
    pendingDrivesRef.current.clear();
    pendingAnalogRef.current.clear();
  }, [board]);

  function acceptInput(event: Extract<EventPayload, { type: "ethernet_frames" | "recording" | "input_applied" | "host_drives" }>) {
    switch (event.type) {
      case "ethernet_frames":
        log.append(decodeFrames(event.bytes));
        setCapture(log.snapshot());
        break;
      case "recording":
        clearPendingDrives();
        if (event.state === "fresh") record({ type: "fresh" });
        else record({ type: "invalid", reason: event.reason });
        break;
      case "input_applied":
        if (event.entry.action.kind === "ethernet" && pendingCable.current === event.entry.action.plugged) {
          pendingCable.current = null;
          setPendingEthernet(false);
        }
        if (event.entry.action.kind === "gpio" && pendingDrivesRef.current.get(event.entry.action.pin) === event.entry.action.level) {
          pendingDrivesRef.current.delete(event.entry.action.pin);
          setPendingDrives(new Map(pendingDrivesRef.current));
        }
        if (event.entry.action.kind === "adc" && pendingAnalogRef.current.get(event.entry.action.channel) === event.entry.action.millivolts) {
          pendingAnalogRef.current.delete(event.entry.action.channel);
          setPendingAnalog(new Map(pendingAnalogRef.current));
        }
        record({ type: "applied", entry: event.entry });
        break;
      case "host_drives":
        clearPendingDrives();
        record({ type: "host_drives", driven: event.driven, analog: event.analog, ethernet: event.ethernet });
        break;
    }
  }

  const sendBoardInput = useCallback((action: BoardInputAction) => {
    if (!allowed("input")) return;
    if (action.kind === "gpio") {
      if (pendingDrivesRef.current.get(action.pin) === action.level) return;
      pendingDrivesRef.current.set(action.pin, action.level);
      setPendingDrives(new Map(pendingDrivesRef.current));
    }
    if (action.kind === "adc") {
      if (pendingAnalogRef.current.has(action.channel)) return;
      pendingAnalogRef.current.set(action.channel, action.millivolts);
      setPendingAnalog(new Map(pendingAnalogRef.current));
    }
    if (action.kind === "ethernet") {
      if (pendingCable.current !== null) return;
      pendingCable.current = action.plugged;
      setPendingEthernet(true);
    }
    send({ type: "board_input", action });
  }, [allowed, send]);

  return {
    setInputCaps, setRecordingBoard, dispatchRecording, clearPendingDrives, clearCapture, acceptInput,
    controls: {
      inputCaps: recordingBoard === board ? inputCaps : undefined,
      recording: recordingBoard === board ? recording : initialRecording(),
      sendBoardInput,
      capture, clearCapture, pendingEthernet,
      pendingDrives: recordingBoard === board ? pendingDrives : new Map<number, DriveLevel>(),
      pendingAnalog: recordingBoard === board ? pendingAnalog : new Map<number, number>(),
    },
  };
}
