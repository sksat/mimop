interface Props {
  kind: "info" | "error";
  message: string;
  onDismiss: () => void;
}

export function SharedLinkNotice({ kind, message, onDismiss }: Props) {
  return (
    <div
      className={`notice notice-${kind}`}
      role={kind === "error" ? "alert" : "status"}
    >
      <span>{message}</span>
      <button type="button" onClick={onDismiss}>Dismiss</button>
    </div>
  );
}
