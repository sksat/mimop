import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import type { BoardInputProps } from "../components/board/pinInput";
import { isControl } from "./busDevices";
import "./parts.css";

const directions = ["up", "down", "left", "right", "press"];
const symbols: Record<string, string> = { up: "▲", down: "▼", left: "◀", right: "▶", press: "●" };
const keys = [
  ["arrowup", "arrowdown", "arrowleft", "arrowright", "enter"],
  ["w", "s", "a", "d", "f"],
];
interface Props {
  config: { devices: string[]; controlPins?: Record<string, number> };
  canvas: RefObject<HTMLCanvasElement | null>;
  input: BoardInputProps;
  running: boolean;
}

export function Parts({ config, canvas, input, running }: Props) {
  const [board, setBoard] = useState(false);
  const [scale, setScale] = useState(1);
  const controls = config.devices.filter(isControl);
  const lcd = config.devices.some((s) => s.startsWith("st7789,"));
  const held = useRef(new Map<string, number>());
  const drive = useRef(input.onDrive);
  useLayoutEffect(() => {
    drive.current = input.onDrive;
  });
  const release = useCallback((id: string) => {
    const pin = held.current.get(id);
    held.current.delete(id);
    if (pin !== undefined && !Array.from(held.current.values()).includes(pin)) drive.current(pin, "release");
  }, []);
  const clear = useCallback(() => {
    for (const id of held.current.keys()) release(id);
  }, [release]);
  function press(id: string, pin: number, high: boolean) {
    if (!input.enabled || held.current.has(id) || pin === undefined) return;
    if (!Array.from(held.current.values()).includes(pin)) drive.current(pin, high ? "high" : "low");
    held.current.set(id, pin);
  }
  useEffect(() => {
    const up = (e: KeyboardEvent) => release(e.key.toLowerCase());
    window.addEventListener("keyup", up);
    window.addEventListener("blur", clear);
    document.addEventListener("visibilitychange", clear);
    return () => {
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", clear);
      document.removeEventListener("visibilitychange", clear);
      clear();
    };
  }, [clear, release]);
  useLayoutEffect(() => {
    if (!running || !input.enabled || board) clear();
  }, [running, input.enabled, board, clear]);
  const bindings = new Map<string, () => void>();
  let stick = 0;
  const pads = controls.map((spec) => {
    const [kind, ...fields] = spec.split(",");
    const values = Object.fromEntries(fields.map((f) => f.split("=")));
    const joystick = kind === "joystick";
    const mapping = joystick ? keys[stick++] : undefined;
    return (
      <div key={spec} className="part-pad">
        <strong>{values.name}</strong>
        <div className={kind}>
          {(joystick ? directions : ["pin"]).map((dir, i) => {
            const pin = config.controlPins?.[values[dir]];
            if (pin === undefined) return null;
            const down = (id: string) => press(id, pin, values.active === "high");
            const key = mapping?.[i];
            if (key) bindings.set(key, () => down(key));
            if (key === "enter") bindings.set(" ", () => down(" "));
            return (
              <button
                type="button"
                key={dir}
                className={dir}
                disabled={!input.enabled}
                aria-label={values.name + " " + dir}
                aria-pressed={input.driven.has(pin)}
                title={values[dir]}
                onPointerDown={(e) => {
                  e.preventDefault();
                  e.currentTarget.closest<HTMLElement>(".parts")?.focus({ preventScroll: true });
                  e.currentTarget.setPointerCapture?.(e.pointerId);
                  down("#" + e.pointerId);
                }}
                onPointerUp={(e) => release("#" + e.pointerId)}
                onPointerCancel={(e) => release("#" + e.pointerId)}
                onLostPointerCapture={(e) => release("#" + e.pointerId)}
              >
                {symbols[dir] ?? values.name}
              </button>
            );
          })}
        </div>
        {mapping && <small>{mapping === keys[0] ? "Arrows · Enter / Space" : "WASD · F"}</small>}
      </div>
    );
  });
  return (
    <>
      <div
        className="parts"
        hidden={!lcd && !controls.length}
        data-board={board}
        tabIndex={0}
        role="group"
        aria-label="Connected parts"
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget)) clear();
        }}
        onKeyDown={(e) => {
          if (
            (e.target as HTMLElement).closest("input,textarea,select,[contenteditable=true]") ||
            e.altKey ||
            e.ctrlKey ||
            e.metaKey
          )
            return;
          const run = bindings.get(e.key.toLowerCase());
          if (run) {
            e.preventDefault();
            e.stopPropagation();
            if (!e.repeat) run();
          }
        }}
      >
        <canvas hidden={!lcd} ref={canvas} aria-label="ST7789" style={{ zoom: scale }} />
        <div className="part-controls">{pads}</div>
        {lcd && (
          <button className="btn display-zoom" onClick={() => setScale(scale === 1 ? 2 : 1)}>
            {scale === 1 ? "2×" : "1×"}
          </button>
        )}
      </div>
      {(lcd || controls.length > 0) && (
        <button className="btn parts-toggle" onClick={() => setBoard(!board)}>
          {board ? "Parts" : "Board"}
        </button>
      )}
    </>
  );
}
