import { Display, Joystick, PushButton, Led } from "@mimop/component-view";
import { useCallback, useEffect, useLayoutEffect, useRef, type ReactNode, type RefObject } from "react";
import type { BoardInputProps } from "../components/board/adapter";
import type { GpioSnapshot } from "../session/protocol";
import { readPinState } from "@mimop/component-view";
import type { Board } from "../wasm";
import { modulePins, type BusComponentInfo } from "./busComponents";
import { isControl } from "./specs";
import "./components.css";

const directions = ["up", "down", "left", "right", "press"];
const keys = [
  ["arrowup", "arrowdown", "arrowleft", "arrowright", "enter"],
  ["w", "s", "a", "d", "f"],
];
export interface ComponentsLayout {
  /** The sample that arranges the components. What the user moved belongs to it. */
  id?: string;
  /** Centres of the components by their spec, in pixels at 100%. */
  at: Record<string, { x: number; y: number }>;
}
interface Props {
  gpio?: GpioSnapshot;
  layout?: ComponentsLayout;
  board: Board;
  componentStatus: BusComponentInfo[];
  config: { components: string[]; controlPins?: Record<string, number> };
  canvas: RefObject<HTMLCanvasElement | null>;
  input: BoardInputProps;
  running: boolean;
}

export function ConnectedComponents({ gpio, board, componentStatus, config, canvas, input, running, layout }: Props) {
  const group = useRef<HTMLDivElement>(null);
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
    const labels: Record<string, string> = {};
    const pressed = new Set<string>();
    (joystick ? directions : ["pin"]).forEach((dir, i) => {
      const pin = config.controlPins?.[values[dir]];
      if (pin === undefined) return;
      labels[dir] = values[dir];
      if (input.driven.has(pin)) pressed.add(dir);
      const key = mapping?.[i];
      if (key) bindings.set(key, () => press(key, pin, values.active === "high"));
      if (key === "enter") bindings.set(" ", () => press(" ", pin, values.active === "high"));
    });
    const Control = joystick ? Joystick : PushButton;
    return <Control name={values.name} labels={labels} pressed={pressed}
      disabled={!input.enabled} disabledReason={input.disabledReason}
      hint={mapping && (mapping === keys[0] ? "Arrows · Enter / Space" : "WASD · F")}
      onFocusGroup={() => group.current?.focus({ preventScroll: true })}
      onChange={(dir, down, id) => down ? press(id, config.controlPins![values[dir]], values.active === "high") : release(id)} />;
  }
  let bus = 0;
  let screen = false;
  const components = config.components.map((spec) => {
    const [kind, ...fields] = spec.split(",");
    const live = isControl(spec) ? undefined : componentStatus[bus++];
    let name = kind.toUpperCase();
    let body: ReactNode = <span className="component-chip" />;
    if (isControl(spec)) {
      const values = Object.fromEntries(fields.map((f) => f.split("=")));
      name = values.name;
      if (kind === "led") {
        const pin = config.controlPins?.[values.pin];
        const { out, oe } = readPinState(gpio, pin);
        const pads = pin !== undefined && pin >= 32 ? gpio?.padHi : gpio?.padLo;
        // Without a pad level, only an output has a known level.
        const known = gpio !== undefined && pin !== undefined && pin < gpio.pinCount && (pads !== undefined || oe);
        const high = pads === undefined || pin === undefined ? out : !!(pads & (1 << (pin % 32)));
        const on = known && high !== (values.active === "low");
        body = <Led name={name} on={on} />;
      } else {
        body = control(kind, values);
      }
    } else if (kind === "st7789" && !screen) {
      // The emulator sends the frames of the first display only.
      screen = true;
      body = <Display ref={canvas} />;
    }
    return (
      <div key={spec} className="component" data-component={spec} data-control={isControl(spec) || undefined} data-x={layout?.at[spec]?.x} data-y={layout?.at[spec]?.y}>
        <ul className="component-pins" aria-label={`${name} pins`}>
          {modulePins(spec, live, board).map(({ signal, pin, linked, reason }) => (
            <li key={signal} data-pin={pin} data-linked={linked} title={reason ?? `${signal.toUpperCase()}: ${pin}`}>
              {signal.toUpperCase()}<small> {pin}</small>
            </li>
          ))}
        </ul>
        <div className="component-body">
          <strong tabIndex={0} title="Drag to move, or press Shift and an arrow key">{name}</strong>
          {body}
        </div>
      </div>
    );
  });
  return (
    <div
      ref={group}
      className="connected-components"
      data-layout={layout?.id}
      hidden={!components.length}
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
      <svg className="component-wires" aria-hidden="true" />
      {components}
    </div>
  );
}
