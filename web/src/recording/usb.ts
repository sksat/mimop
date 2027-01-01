import type { RecordedInput } from "./types";

// DESIGN §13.5. Keep the bridge's applied ticks and accepted byte counts.
export function* usbInputs(jsonl: string): Generator<RecordedInput> {
  for (const line of jsonl.split("\n")) {
    if (!line) continue;
    const { tick, usb, dtr, bytes, text } = JSON.parse(line);
    switch (usb) {
      case "peer":
        yield { tick, action: { kind: "usb_peer", spec: text, bytes: bytes ?? [] } };
        break;
      case "plug":
      case "unplug":
        yield { tick, action: { kind: "usb_cable", plugged: usb === "plug" } };
        break;
      case "dtr":
        yield { tick, action: { kind: "usb_dtr", high: dtr } };
        break;
      case "serial":
        yield { tick, action: { kind: "usb_serial", bytes } };
    }
  }
}
