interface LedIndicatorProps {
  on: boolean | undefined;
}

export function LedIndicator({ on }: LedIndicatorProps) {
  if (on === undefined) return null;

  return (
    <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
      <span style={{ fontWeight: "bold" }}>LED</span>
      <div
        style={{
          width: 20,
          height: 20,
          borderRadius: "50%",
          backgroundColor: on ? "#0f0" : "#333",
          border: "1px solid #555",
          boxShadow: on ? "0 0 8px #0f0" : "none",
          transition: "background-color 0.1s, box-shadow 0.1s",
        }}
      />
      <span style={{ fontFamily: "monospace", fontSize: 12 }}>
        {on ? "ON" : "OFF"}
      </span>
    </div>
  );
}
