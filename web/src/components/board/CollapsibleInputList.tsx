import { useId, useState, type ReactNode } from "react";

export function CollapsibleInputList({ className, summary, enabled, disabledReason, children }: {
  className?: string;
  summary: string;
  enabled: boolean;
  disabledReason?: string;
  children: ReactNode | ((disabledReasonId: string | undefined) => ReactNode);
}) {
  // The body mounts only while open: the drawing already carries every pin
  // label, and a second hidden copy would double each label in the DOM.
  const [open, setOpen] = useState(false);
  const reasonId = useId();
  return <details className={className ? `pin-input-list ${className}` : "pin-input-list"} open={open} onToggle={(event) => setOpen(event.currentTarget.open)}>
    <summary>{summary}</summary>
    {open && <div className="pin-input-list-body">
      {!enabled && <p id={reasonId}>{disabledReason ?? "Pins are unavailable"}</p>}
      {typeof children === "function" ? children(enabled ? undefined : reasonId) : children}
    </div>}
  </details>;
}
