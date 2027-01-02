import { PixelStrip, Display, Joystick, PushButton, Led, readPinState } from "@sksat/mimop-component-view";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from "react";
import type { BoardInputProps } from "../components/board/adapter";
import type { GpioSnapshot } from "../session/protocol";
import type { Board } from "../wasm";
import { modulePins, returnRail, type BusComponentInfo } from "./busComponents";
import { ComponentPanel, type ComponentEditing } from "./ComponentPanel";
import { chipLabel } from "./components";
import { isControl } from "./specs";
import "./components.css";

const directions = ["up", "down", "left", "right", "press"];
const keys = [
  ["arrowup", "arrowdown", "arrowleft", "arrowright", "enter"],
  ["w", "s", "a", "d", "f"],
];
const fieldsOf = (spec: string): Record<string, string> =>
  Object.fromEntries(spec.split(",").slice(1).map((field) => field.split("=")));
const litPixels = (rgb: ArrayLike<number> = []) =>
  Array.from({ length: rgb.length / 3 }, (_, i) => rgb[i * 3] || rgb[i * 3 + 1] || rgb[i * 3 + 2]).filter(Boolean).length;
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
  /** Without it, a click on a component does nothing. */
  editing?: ComponentEditing;
}

export function ConnectedComponents({ gpio, board, componentStatus, config, canvas, input, running, layout, editing }: Props) {
  // The specs are those of the component before and after an edit.
  const [opened, setOpened] = useState<{ index: number; specs: string[]; keyboard: boolean; project?: object }>();
  const [anchor, setAnchor] = useState<HTMLDivElement | null>(null);
  const closePanel = useCallback(() => setOpened(undefined), []);
  const shown = opened?.project === editing?.project && opened?.specs.includes(config.components[opened.index]) ? opened : undefined;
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
  // Specs may repeat, so a component is identified by its position.
  const countBefore = (index: number, matches: (spec: string) => boolean) => config.components.slice(0, index).filter(matches).length;
  const joysticks = config.components.filter((spec) => spec.startsWith("joystick,"));
  function runKey(key: string) {
    for (const [stick, spec] of joysticks.entries()) {
      const values = fieldsOf(spec);
      const index = keys[stick]?.indexOf(key === " " ? "enter" : key) ?? -1;
      const pin = config.controlPins?.[values[directions[index]]];
      if (pin !== undefined) return () => press(key, pin, values.active === "high");
    }
  }
  function control(index: number, kind: string, values: Record<string, string>) {
    const joystick = kind === "joystick";
    const mapping = joystick ? keys[countBefore(index, (spec) => spec.startsWith("joystick,"))] : undefined;
    const labels: Record<string, string> = {};
    const pressed = new Set<string>();
    (joystick ? directions : ["pin"]).forEach((dir) => {
      const pin = config.controlPins?.[values[dir]];
      if (pin === undefined) return;
      labels[dir] = values[dir];
      if (input.driven.has(pin)) pressed.add(dir);
    });
    const Control = joystick ? Joystick : PushButton;
    return <Control name={values.name} labels={labels} pressed={pressed}
      disabled={!input.enabled} disabledReason={input.disabledReason}
      hint={mapping && (mapping === keys[0] ? "Arrows · Enter / Space" : "WASD · F")}
      onFocusGroup={() => group.current?.focus({ preventScroll: true })}
      onChange={(dir, down, id) => down ? press(id, config.controlPins![values[dir]], values.active === "high") : release(id)} />;
  }
  function pressedNames(kind: string, values: Record<string, string>) {
    const down = (kind === "joystick" ? directions : ["pin"]).filter((dir) => {
      const pin = config.controlPins?.[values[dir]];
      return pin !== undefined && input.driven.has(pin);
    });
    if (!down.length) return "Released";
    return kind === "joystick" ? `Pressed: ${down.join(", ")}` : "Pressed";
  }
  // The emulator sends the frames of the first display only.
  const screen = config.components.findIndex((spec) => spec.startsWith("st7789,"));
  const components = config.components.map((spec, index) => {
    const [kind] = spec.split(",");
    let state: string | undefined;
    const live = isControl(spec) ? undefined : componentStatus[countBefore(index, (other) => !isControl(other))];
    let name = kind.toUpperCase();
    const { title, detail } = chipLabel(spec);
    let body: ReactNode = <span className="component-chip" />;
    if (isControl(spec)) {
      const values = fieldsOf(spec);
      name = values.name;
      if (kind === "ws2812") {
        name = "WS2812";
        state = `${litPixels(gpio?.ws2812)} of ${Number(values.width || 1) * Number(values.height || 1)} lit`;
        body = <PixelStrip width={Number(values.width || 1)} rgb={gpio?.ws2812 ?? []} />;
      } else if (kind === "led") {
        const pin = config.controlPins?.[values.pin];
        const { out, oe } = readPinState(gpio, pin);
        const pads = pin !== undefined && pin >=64 ? gpio?.padUpper?.[(pin>>5)-2] : pin !== undefined && pin >= 32 ? gpio?.padHi : gpio?.padLo;
        // Without a pad level, only an output has a known level.
        const known = gpio !== undefined && pin !== undefined && pin < gpio.pinCount && (pads !== undefined || oe);
        const high = pads === undefined || pin === undefined ? out : !!(pads & (1 << (pin % 32)));
        const on = known && high !== (values.active === "low");
        body = <Led name={name} on={on} />;
        state = known ? on ? "On" : "Off" : "Unknown until the firmware starts";
      } else {
        body = control(index, kind, values);
        state = pressedNames(kind, values);
      }
    } else if (index === screen) {
      const { width, height } = fieldsOf(spec);
      body = <Display ref={canvas} width={Number(width || 240)} height={Number(height || 240)} />;
    }
    const element = (
      <div key={`${spec}#${countBefore(index, (other) => other === spec)}`} className="component" data-component={spec} data-selected={index === shown?.index || undefined}
        ref={index === shown?.index ? setAnchor : undefined}
        onClick={editing && (e => {
          if ((e.target as Element).closest("button, input")) return;
          setOpened({ index, specs: [spec], keyboard: false, project: editing.project });
          // The keys keep operating the joystick.
          group.current?.focus({ preventScroll: true });
        })} data-control={isControl(spec) || undefined} data-x={layout?.at[spec]?.x} data-y={layout?.at[spec]?.y}>
        <ul className="component-pins" aria-label={`${name} pins`}>
          {modulePins(spec, live, board).map(({ signal, pin, linked, reason }) => (
            <li key={signal} data-pin={pin} data-linked={linked} title={reason ?? `${signal.toUpperCase()}: ${pin}`}>
              {signal === "PIN" ? pin : <>{signal.toUpperCase()}<small> {pin}</small></>}
            </li>
          ))}
          {isControl(spec) && <li data-pin={returnRail(spec, board)} data-rail data-linked>{returnRail(spec, board)}</li>}
        </ul>
        <div className="component-body">
          <strong tabIndex={0} title={`${editing ? "Click for properties. " : ""}Drag to move, or press Shift and an arrow key`}
            {...editing && { role: "button", "aria-haspopup": "dialog", "aria-label": `${title ?? name} properties` }}
            onKeyDown={editing && (e => {
              if (e.key !== "Enter" && e.key !== " ") return;
              e.preventDefault();
              e.stopPropagation();
              setOpened({ index, specs: [spec], keyboard: true, project: editing.project });
            })}>{title ?? name}</strong>
          {detail && <small>{detail}</small>}
          {body}
        </div>
      </div>
    );
    return { element, state };
  });
  return <>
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
        const run = runKey(e.key.toLowerCase());
        if (run) {
          e.preventDefault();
          e.stopPropagation();
          if (!e.repeat) run();
        }
      }}
    >
      <svg className="component-wires" aria-hidden="true" />
      {components.map(({ element }) => element)}
    </div>
    {shown && anchor && editing && <ComponentPanel {...editing} key={shown.index} board={board} specs={config.components} index={shown.index}
      live={isControl(config.components[shown.index]) ? undefined : componentStatus[countBefore(shown.index, (other) => !isControl(other))]}
      state={components[shown.index].state} target={anchor} opener={shown.keyboard ? anchor.querySelector("strong") : null}
      close={closePanel} onApply={(to) => setOpened({ ...shown, specs: [config.components[shown.index], to] })} />}
  </>;
}
