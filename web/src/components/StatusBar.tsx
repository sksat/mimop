interface StatusBarProps {
  board: string;
  halted: boolean;
  haltReason: string | undefined;
  running: boolean;
  error: string | null;
}

export function StatusBar({
  board,
  halted,
  haltReason,
  running,
  error,
}: StatusBarProps) {
  let status: string;
  let statusColor: string;

  if (error) {
    status = `Error: ${error}`;
    statusColor = "#f44";
  } else if (halted) {
    status = `Halted${haltReason ? `: ${haltReason}` : ""}`;
    statusColor = "#f80";
  } else if (running) {
    status = "Running";
    statusColor = "#0f0";
  } else {
    status = "Paused";
    statusColor = "#aaa";
  }

  return (
    <div
      className="status-bar"
      style={{
        display: "flex",
        justifyContent: "space-between",
        alignItems: "center",
        padding: "4px 8px",
        backgroundColor: "#222",
        borderRadius: 4,
        fontSize: 13,
        fontFamily: "monospace",
      }}
    >
      <span>Board: {board}</span>
      <span style={{ color: statusColor }}>{status}</span>
    </div>
  );
}
