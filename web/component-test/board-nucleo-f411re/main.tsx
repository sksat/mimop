import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { Nucleo64Board } from "../../src/components/board/Nucleo64Board";

export function TestBoard() {
  const [ledOn, setLedOn] = useState(false);
  const [d9High, setD9High] = useState(false);
  const [enabled, setEnabled] = useState(true);
  const [b1, setB1] = useState(false);
  const [driven, setDriven] = useState(new Map<number, "high" | "low">());
  return <div className="workbench" style={{ maxWidth: 560 }}>
    <button onClick={() => setLedOn((v) => !v)}>Toggle LD2</button>
    <button onClick={() => setD9High((v) => !v)}>Toggle D9</button>
    <button onClick={() => setEnabled((v) => !v)}>Toggle inputs</button>
    <output aria-label="B1 state">{b1 ? "pressed" : "released"}</output>
    <Nucleo64Board board="nucleo-f411re" ledOn={ledOn} gpio={{ pinCount: 64, outputLo: 0, outputEnableLo: 0, outputHi: d9High ? 1 << 7 : 0, outputEnableHi: d9High ? 1 << 7 : 0 }} input={{
      enabled, driven, caps: { buttons: ["B1"], reset: true, adcChannels: 0, uartPorts: 1, gpioDriveLo: 0xffffffff, gpioDriveHi: 0xffffffff },
      onDrive: (pin, level) => setDriven((old) => { const next = new Map(old); if (level === "release") next.delete(pin); else next.set(pin, level); return next; }),
      onButton: (_, pressed) => setB1(pressed), onReset: () => {},
    }} />
  </div>;
}
createRoot(document.getElementById("root")!).render(<StrictMode><TestBoard /></StrictMode>);
