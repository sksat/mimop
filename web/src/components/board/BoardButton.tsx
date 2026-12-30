import type { ReactNode } from "react";
import { useMomentaryButton } from "../useMomentaryButton";
import type { BoardInputProps } from "./pinInput";

export function BoardButton({ action, input, children }: {
  action: "B1" | "RESET";
  input?: BoardInputProps;
  children: ReactNode;
}) {
  const user = action === "B1";
  const supported = user ? input?.caps?.buttons.includes(action) && input.onButton : input?.caps?.reset && input.onReset;
  const enabled = !!supported && !!input?.enabled;
  const handlers = useMomentaryButton(action, enabled, user ? input?.onButton : undefined);
  if (!supported || !input) return <>{children}</>;

  const label = user ? "B1 (user button)" : "RESET";
  return (
    <g className="board-switch" role="button" aria-label={label} aria-disabled={!enabled}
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
          input.onButton?.("B1", true);
          input.onButton?.("B1", false);
        }
      }}>
      <title>{enabled ? label : input.disabledReason ?? label}</title>
      {children}
    </g>
  );
}
