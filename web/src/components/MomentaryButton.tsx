import { useEffect, useRef } from "react";

export function MomentaryButton({ name, label, className, enabled, onButton }: {
  name: string;
  label?: string;
  className?: string;
  enabled: boolean;
  onButton: (name: string, pressed: boolean) => void;
}) {
  const down = useRef(false);
  useEffect(() => {
    if (!enabled && down.current) {
      down.current = false;
      onButton(name, false);
    }
  }, [enabled, name, onButton]);
  const set = (pressed: boolean) => {
    if (pressed && (!enabled || down.current)) return;
    if (!pressed && !down.current) return;
    down.current = pressed;
    onButton(name, pressed);
  };
  return (
    <button
      type="button"
      aria-label={label}
      className={className}
      disabled={!enabled}
      onPointerDown={() => set(true)}
      onPointerUp={() => set(false)}
      onPointerLeave={() => set(false)}
      onKeyDown={(event) => {
        if (event.key === " " || event.key === "Enter") {
          event.preventDefault();
          set(true);
        }
      }}
      onKeyUp={(event) => {
        if (event.key === " " || event.key === "Enter") set(false);
      }}
      onBlur={() => set(false)}
    >
      {name}
    </button>
  );
}

