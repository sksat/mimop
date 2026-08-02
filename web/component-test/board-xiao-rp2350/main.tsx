import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../src/styles/workbench.css";
import { XiaoRp2350Board } from "../../src/components/board/XiaoRp2350";

/** GPIO26 is D0 on the XIAO header — enough to exercise the overlay. */
const D0_GPIO = 26;

export function XiaoRp2350BoardTest() {
  const [ledOn, setLedOn] = useState<boolean | undefined>(undefined);
  const [d0High, setD0High] = useState(false);

  return (
    <div className="workbench" style={{ maxWidth: 560 }}>
      <h1 className="workbench-title">
        <span aria-hidden="true">&gt;</span> XiaoRp2350Board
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
        <button
          className="btn"
          onClick={() => setD0High((prev) => !prev)}
          aria-pressed={d0High}
        >
          D0 {d0High ? "HIGH" : "LOW"}
        </button>
      </div>

      <XiaoRp2350Board
        ledOn={ledOn}
        gpio={{
          pinCount: 48,
          outputLo: d0High ? (1 << D0_GPIO) >>> 0 : 0,
          outputEnableLo: d0High ? (1 << D0_GPIO) >>> 0 : 0,
          outputHi: 0,
          outputEnableHi: 0,
        }}
      />
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <XiaoRp2350BoardTest />
  </StrictMode>,
);
