import { useCallback, useEffect, useRef, type KeyboardEvent, type PointerEvent } from "react";

export function useMomentaryButton(name: string, enabled: boolean, onButton?: (name: string, pressed: boolean) => void) {
  const held = useRef<(() => void) | null>(null);
  const release = useCallback(() => {
    const finish = held.current;
    held.current = null;
    finish?.();
  }, []);

  useEffect(() => {
    if (enabled) return release;
  }, [enabled, name, release]);

  function press(target: Element) {
    if (!enabled || held.current) return;
    target.setAttribute("data-pressed", "");
    held.current = () => {
      target.removeAttribute("data-pressed");
      onButton?.(name, false);
    };
    onButton?.(name, true);
  }
  return {
    onPointerDown(event: PointerEvent) {
      if (event.button > 0) return;
      const target = event.target as Element;
      // Touch implicitly captures the pointer and otherwise suppresses pointerleave.
      if (target.hasPointerCapture?.(event.pointerId)) target.releasePointerCapture(event.pointerId);
      press(event.currentTarget);
    },
    onPointerUp: release,
    onPointerLeave: release,
    onPointerCancel: release,
    onBlur: release,
    onKeyDown(event: KeyboardEvent) {
      if (event.key === " " || event.key === "Enter") {
        event.preventDefault();
        if (!event.repeat) press(event.currentTarget);
      }
    },
    onKeyUp(event: KeyboardEvent) {
      if (event.key === " " || event.key === "Enter") release();
    },
  };
}
