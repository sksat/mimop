import { useRef } from "react";

const symbols: Record<string, string> = { up: "▲", down: "▼", left: "◀", right: "▶", press: "●" };
interface ControlProps {
  name: string;
  disabled?: boolean;
  disabledReason?: string;
  hint?: string;
  labels?: Record<string, string>;
  pressed?: ReadonlySet<string>;
  onFocusGroup?: () => void;
  onChange: (direction: string, pressed: boolean, source: string) => void;
}

function Pad({ name, disabled, disabledReason, hint, labels, pressed, onChange, onFocusGroup, joystick }: ControlProps & { joystick: boolean }) {
  const held = useRef(new Set<string>());
  function change(dir: string, down: boolean, source: string) {
    if (down) held.current.add(source);
    else if (!held.current.delete(source)) return;
    onChange(dir, down, source);
  }
  return <div className="component-pad">
    <div className={joystick ? "joystick" : "button"}>
      {(joystick ? Object.keys(symbols) : ["pin"]).map(dir => {
        if (labels && !labels[dir]) return null;
        const release = (e: React.PointerEvent) => change(dir, false, "#" + e.pointerId);
        return <button type="button" key={dir} className={dir} disabled={disabled} aria-description={disabledReason}
          aria-label={name + " " + dir} aria-pressed={pressed?.has(dir) ?? false} title={labels?.[dir]}
          onPointerDown={e => {
            e.preventDefault();
            onFocusGroup?.();
            e.currentTarget.setPointerCapture?.(e.pointerId);
            change(dir, true, "#" + e.pointerId);
          }}
          onPointerUp={release} onPointerCancel={release} onLostPointerCapture={release}
          onKeyDown={e => {
            if (e.key === " " || e.key === "Enter") {
              e.preventDefault();
              e.stopPropagation();
              if (!e.repeat) change(dir, true, e.key.toLowerCase());
            }
          }}
          onBlur={() => {
            change(dir, false, " ");
            change(dir, false, "enter");
          }}
          onKeyUp={e => {
            if (e.key === " " || e.key === "Enter") change(dir, false, e.key.toLowerCase());
          }}>
          {symbols[dir] ?? name}
        </button>;
      })}
    </div>
    {hint && <small>{hint}</small>}
  </div>;
}

export function Joystick(props: ControlProps) {
  return <Pad {...props} joystick />;
}

export function PushButton(props: ControlProps) {
  return <Pad {...props} joystick={false} />;
}
