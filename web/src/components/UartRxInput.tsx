import { parseHex } from "../terminal/hex";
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
  hex?: boolean;
  defaultLineEnding?: UartLineEnding;
  onSend: (data: Uint8Array) => void;
  disabled?: boolean;
  disabledReason?: string;
}

export function UartRxInput({ label, hex, defaultLineEnding = "lf", onSend, disabled, disabledReason }: UartRxInputProps) {
  const [draft, setDraft] = useState("");
  const [bytes, setBytes] = useState("");
  const [invalid, setInvalid] = useState(false);
  const text = hex ? bytes : draft;
  const setText = hex ? setBytes : setDraft;
  const [ending, setEnding] = useState<UartLineEnding>(defaultLineEnding);
  const composingRef = useRef(false);
  const inputAriaLabel = `Send to ${label}`;

  const handleSend = () => {
    // A click during IME conversion must not send an unconfirmed candidate.
    if (disabled || composingRef.current) return;
    const payload = hex ? parseHex(text) : new TextEncoder().encode(text + LINE_ENDING_LITERAL[ending]);
    if (!payload) {
      setInvalid(true);
      return;
    }
    if (payload.length === 0) return;
    onSend(payload);
    setText("");
  };

  return (
    <div className="uart-rx-row">
      <label className="uart-send-field">
        <input
          type="text"
          disabled={disabled} aria-description={disabledReason}
          value={text}
          aria-label={inputAriaLabel}
          placeholder={hex ? "68 65 0d" : inputAriaLabel}
          aria-invalid={hex && invalid}
          className="uart-rx-text"
          onChange={(e) => { setText(e.target.value); setInvalid(false); }}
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
        {hex && invalid && <span role="alert">Invalid hex bytes</span>}
      </label>
      {!hex && <select
        className="uart-rx-ending"
        disabled={disabled} aria-description={disabledReason}
        aria-label="Line ending"
        value={ending}
        onChange={(e) => setEnding(e.target.value as UartLineEnding)}
      >
        <option value="lf">LF</option>
        <option value="cr">CR</option>
        <option value="crlf">CRLF</option>
        <option value="none">None</option>
      </select>}
      <button
        className="uart-rx-send"
        disabled={disabled} aria-description={disabledReason}
        type="button"
        onClick={handleSend}
      >
        Send
      </button>
    </div>
  );
}
