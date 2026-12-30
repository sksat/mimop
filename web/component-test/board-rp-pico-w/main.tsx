import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { Board } from "@sksat/mimop-component-view";

export function PicoWBoardTest() {
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);

  return (
    <div className="workbench" style={{ maxWidth: 560 }}>
      <h1 className="workbench-title">
        <span aria-hidden="true">&gt;</span> PicoWBoard
      </h1>

      <div style={{ display: "flex", gap: 8, marginBottom: 12 }}>
        <button
          className="btn"
          onClick={() => setLedOn(undefined)}
          aria-pressed={ledOn === undefined}
        >
          undefined
        </button>
        <button
          className="btn"
          onClick={() => setLedOn(false)}
          aria-pressed={ledOn === false}
        >
          OFF
        </button>
        <button
          className="btn btn-run"
          onClick={() => setLedOn(true)}
          aria-pressed={ledOn === true}
        >
          ON
        </button>
      </div>

      <Board id="pico-w" state={{ ledOn }} />
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <PicoWBoardTest />
  </StrictMode>,
);
