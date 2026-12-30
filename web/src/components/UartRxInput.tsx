import { useRef, useState } from "react";

type UartLineEnding = "lf" | "cr" | "crlf" | "none";

const LINE_ENDING_LITERAL: Record<UartLineEnding, string> = {
  lf: "\n",
  cr: "\r",
  crlf: "\r\n",
  none: "",
};

interface UartRxInputProps {
  label: string;
  defaultLineEnding?: UartLineEnding;
  onSend: (data: Uint8Array) => void;
  disabled?: boolean;
}

export function UartRxInput({ label, defaultLineEnding = "lf", onSend, disabled }: UartRxInputProps) {
  const [text, setText] = useState("");
  const [ending, setEnding] = useState<UartLineEnding>(defaultLineEnding);
  const composingRef = useRef(false);
  const inputAriaLabel = `Send to ${label}`;

  const handleSend = () => {
    // A click during IME conversion must not send an unconfirmed candidate.
    if (disabled || composingRef.current) return;
    const payload = text + LINE_ENDING_LITERAL[ending];
    if (payload.length === 0) return;
    onSend(new TextEncoder().encode(payload));
    setText("");
  };

  return (
    <div className="uart-rx-row">
      <label className="uart-send-field">
        <input
          type="text"
          disabled={disabled}
          value={text}
          aria-label={inputAriaLabel}
          placeholder={inputAriaLabel}
          className="uart-rx-text"
          onChange={(e) => setText(e.target.value)}
          onCompositionStart={() => {
            composingRef.current = true;
          }}
          onCompositionEnd={() => {
            composingRef.current = false;
          }}
          onKeyDown={(e) => {
            if (
              e.key === "Enter" &&
              !e.shiftKey &&
              !composingRef.current &&
              !e.nativeEvent.isComposing
            ) {
              e.preventDefault();
              handleSend();
            }
          }}
        />
      </label>
      <select
        className="uart-rx-ending"
        disabled={disabled}
        aria-label="Line ending"
        value={ending}
        onChange={(e) => setEnding(e.target.value as UartLineEnding)}
      >
        <option value="lf">LF</option>
        <option value="cr">CR</option>
        <option value="crlf">CRLF</option>
        <option value="none">None</option>
      </select>
      <button
        className="uart-rx-send"
        disabled={disabled}
        type="button"
        onClick={handleSend}
      >
        Send
      </button>
    </div>
  );
}
