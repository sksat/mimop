import { useCallback, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import type { BoardInputProps } from "../components/board/pinInput";
import type { Board } from "../wasm";
import { isControl, partPins, type BusDeviceInfo } from "./busDevices";
import "./parts.css";

const directions = ["up", "down", "left", "right", "press"];
const symbols: Record<string, string> = { up: "▲", down: "▼", left: "◀", right: "▶", press: "●" };
const keys = [
  ["arrowup", "arrowdown", "arrowleft", "arrowright", "enter"],
  ["w", "s", "a", "d", "f"],
];
export interface PartsLayout {
  /** "parts" shows the parts without the board and its wires at first. */
  view?: "parts";
  /** The sample that arranges the parts. What the user moved belongs to it. */
  id?: string;
  /** Centres of the parts by their spec, in pixels at 100%. */
  at: Record<string, { x: number; y: number }>;
}
interface Props {
  layout?: PartsLayout;
  board: Board;
  devices: BusDeviceInfo[];
  config: { devices: string[]; controlPins?: Record<string, number> };
  canvas: RefObject<HTMLCanvasElement | null>;
  input: BoardInputProps;
  running: boolean;
}

export function Parts({ board, devices, config, canvas, input, running, layout }: Props) {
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
    if (!running || !input.enabled) clear();
  }, [running, input.enabled, clear]);
  const bindings = new Map<string, () => void>();
  let stick = 0;
  function control(kind: string, values: Record<string, string>) {
    const joystick = kind === "joystick";
    const mapping = joystick ? keys[stick++] : undefined;
    return (
      <div className="part-pad">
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
                disabled={!input.enabled} aria-description={input.disabledReason}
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
  }
  let bus = 0;
  let screen = false;
  const parts = config.devices.map((spec) => {
    const [kind, ...fields] = spec.split(",");
    const live = isControl(spec) ? undefined : devices[bus++];
    let name = kind.toUpperCase();
    let body: ReactNode = <span className="part-chip" />;
    if (isControl(spec)) {
      const values = Object.fromEntries(fields.map((f) => f.split("=")));
      name = values.name;
      body = control(kind, values);
    } else if (kind === "st7789" && !screen) {
      // The emulator sends the frames of the first display only.
      screen = true;
      body = <canvas ref={canvas} width={240} height={240} aria-label="ST7789" />;
    }
    return (
      <div key={spec} className="part" data-part={spec} data-control={isControl(spec) || undefined} data-x={layout?.at[spec]?.x} data-y={layout?.at[spec]?.y}>
        <ul className="part-pins" aria-label={`${name} pins`}>
          {partPins(spec, live, board).map(({ signal, pin, linked, reason }) => (
            <li key={signal} data-pin={pin} data-linked={linked} title={reason ?? `${signal.toUpperCase()}: ${pin}`}>
              {signal.toUpperCase()}<small> {pin}</small>
            </li>
          ))}
        </ul>
        <div className="part-body">
          <strong tabIndex={0} title="Drag to move, or press Shift and an arrow key">{name}</strong>
          {body}
        </div>
      </div>
    );
  });
  return (
    <div
      className="parts"
      data-view={layout?.view}
      data-layout={layout?.id}
      hidden={!parts.length}
      tabIndex={0}
      role="group"
      aria-label="Connected components"
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) clear();
      }}
      onKeyDown={(e) => {
        if (
          (e.target as HTMLElement).closest("input,textarea,select,[contenteditable=true]") ||
          e.altKey ||
          e.ctrlKey ||
          e.metaKey ||
          (e.shiftKey && e.key.startsWith("Arrow"))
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
      <svg className="part-wires" aria-hidden="true" />
      {parts}
    </div>
  );
}
