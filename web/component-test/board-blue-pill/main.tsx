import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { BluePillBoard } from "../../src/components/board/BluePillBoard";

export function TestBoard() {
  const [ledOn, setLedOn] = useState(false);
  const [driven, setDriven] = useState(new Map<number, "high" | "low">());
  return <div className="workbench" style={{ maxWidth: 560 }}>
    <button onClick={() => setLedOn(v => !v)}>Toggle PC13</button>
    <BluePillBoard ledOn={ledOn} input={{
      enabled: true, driven,
      caps: { buttons: [], reset: true, adcChannels: 0x3ff, uartPorts: 7, gpioDriveLo: 0xffffffff, gpioDriveHi: 0x3e000 },
      onDrive: (pin, level) => setDriven(old => {
        const next = new Map(old);
        if (level === "release") next.delete(pin);
        else next.set(pin, level);
        return next;
      }),
      onReset: () => setLedOn(false),
    }} />
  </div>;
}
createRoot(document.getElementById("root")!).render(<StrictMode><TestBoard /></StrictMode>);
