import { useEffect, useRef } from "react";

const MAX_LENGTH = 100_000;

interface UartTerminalProps {
  output: string;
  label?: string;
}

export function UartTerminal({ output, label = "UART0 Output" }: UartTerminalProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    const el = textareaRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [output]);

  const displayed =
    output.length > MAX_LENGTH
      ? "...(truncated)\n" + output.slice(-MAX_LENGTH)
      : output;

  return (
    <div>
      <div className="uart-label">{label}</div>
      <textarea
        ref={textareaRef}
        readOnly
        value={displayed}
        style={{
          width: "100%",
          height: 200,
          fontFamily: "monospace",
          fontSize: 13,
          backgroundColor: "#1a1a1a",
          color: "#0f0",
          border: "1px solid #333",
          borderRadius: 4,
          padding: 8,
          resize: "vertical",
          display: "block",
          marginTop: 4,
        }}
      />
    </div>
  );
}
