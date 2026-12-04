import type { RefObject } from "react";

interface Props {
  kind: "info" | "error";
  message: string;
  onDismiss: () => void;
  returnFocusTo?: RefObject<HTMLElement | null>;
}

export function SharedLinkNotice({ kind, message, onDismiss, returnFocusTo }: Props) {
  return (
    <div
      className={`notice notice-${kind}`}
      role={kind === "error" ? "alert" : "status"}
    >
      <span>{message}</span>
      <button type="button" aria-label="Dismiss shared link notice" onClick={() => {
        onDismiss();
        returnFocusTo?.current?.focus();
      }}>Dismiss</button>
    </div>
  );
}
