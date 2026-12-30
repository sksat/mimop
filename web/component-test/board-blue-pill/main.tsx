import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { Board } from "@sksat/mimop-component-view";

export function TestBoard() {
  const [ledOn, setLedOn] = useState(false);
  return <div className="workbench" style={{ maxWidth: 560 }}>
    <button onClick={() => setLedOn(v => !v)}>Toggle PC13</button>
    <Board id="blue-pill" state={{ ledOn }} input={{
      enabled: true, onPin: () => {},
      onReset: () => setLedOn(false),
    }} />
  </div>;
}
createRoot(document.getElementById("root")!).render(<StrictMode><TestBoard /></StrictMode>);
