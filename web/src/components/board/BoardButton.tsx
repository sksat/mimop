import type { ReactNode } from "react";
import { useMomentaryButton } from "../useMomentaryButton";
import type { BoardInputProps } from "./pinInput";

export type SwitchBox = [x: number, y: number, width: number, height: number];

export function BoardButton({ action, input, box, children }: {
  action: "B1" | "B2" | "B3" | "B4" | "RESET" | "R" | "B";
  input?: BoardInputProps;
  box: SwitchBox;
  children?: ReactNode;
}) {
  const user = action !== "RESET";
  const supported = user ? input?.caps?.buttons.includes(action) && input.onButton : input?.caps?.reset && input.onReset;
  const enabled = !!supported && !!input?.enabled;
  const handlers = useMomentaryButton(action, enabled, user ? input?.onButton : undefined);
  if (!supported || !input) return <>{children}</>;

  const [x, y, width, height] = box;
  const label = action === "B1" ? "B1 (user button)" : action;
  return (
    <g className="board-switch" role="button" aria-label={label} aria-disabled={!enabled} aria-description={input.disabledReason}
      tabIndex={enabled ? 0 : -1} {...handlers}
      onKeyDown={event => {
        handlers.onKeyDown(event);
        if (!user && enabled && !event.repeat && (event.key === " " || event.key === "Enter")) input.onReset?.();
      }}
      onClick={event => {
        if (!enabled) return;
        if (!user) input.onReset?.();
        else if (event.detail === 0) {
          // Assistive technology can activate without pointer or key events.
          input.onButton?.(action, true);
          input.onButton?.(action, false);
        }
      }}>
      <title>{enabled ? label : input.disabledReason ?? label}</title>
      {children && <g>{children}</g>}
      <rect className="switch-target" x={x} y={y} width={width} height={height}
        fill="transparent" stroke="transparent" vectorEffect="non-scaling-stroke" />
    </g>
  );
}
