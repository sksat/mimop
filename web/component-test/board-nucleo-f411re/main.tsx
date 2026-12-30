import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { Board } from "@sksat/mimop-component-view";

export function TestBoard() {
  const [ledOn, setLedOn] = useState(false);
  const [d9High, setD9High] = useState(false);
  const [enabled, setEnabled] = useState(true);
  const [b1, setB1] = useState(false);
  return <div className="workbench" style={{ maxWidth: 560 }}>
    <button onClick={() => setLedOn((v) => !v)}>Toggle LD2</button>
    <button onClick={() => setD9High((v) => !v)}>Toggle D9</button>
    <button onClick={() => setEnabled((v) => !v)}>Toggle inputs</button>
    <output aria-label="B1 state">{b1 ? "pressed" : "released"}</output>
    <Board id="nucleo-f411re" state={{ ledOn, gpio: { pinCount: 64, outputLo: 0, outputEnableLo: 0, outputHi: d9High ? 1 << 7 : 0, outputEnableHi: d9High ? 1 << 7 : 0 } }} input={{
      enabled, onPin: () => {},
      buttons: ["B1"], onButton: (_, pressed) => setB1(pressed), onReset: () => {},
    }} />
  </div>;
}
createRoot(document.getElementById("root")!).render(<StrictMode><TestBoard /></StrictMode>);
