import { memo, useEffect, useMemo, useRef, useState } from "react";

const MAX_LENGTH = 100_000;

/**
 * UI-7: line-ending appended to every transmitted line. Matches the
 * conventions of most terminal emulators. `"none"` sends the raw text
 * only — useful for firmware that echoes each byte and terminates on
 * its own protocol byte (e.g. `\0`).
 */
export type UartLineEnding = "lf" | "cr" | "crlf" | "none";

const LINE_ENDING_LITERAL: Record<UartLineEnding, string> = {
  lf: "\n",
  cr: "\r",
  crlf: "\r\n",
  none: "",
};

interface UartTerminalProps {
  output: string;
  label?: string;
  /**
   * UI-7: optional TX callback. When provided, the component renders a
   * single-line input + Send button + line-ending selector below the
   * readonly output. Absent — the historical readonly-only shape used
   * for RTT/defmt output where the device has no RX path.
   */
  onSend?: (data: Uint8Array) => void;
  /**
   * UI-7: initial line terminator appended before encoding. Default
   * `"lf"` matches typical UNIX-line firmware; switch to `"crlf"` for
   * many classic Arduino sketches that expect DOS line endings.
   *
   * UI-8 nit (9): named `default*` to signal that this is a
   * mount-time snapshot only. The `UartRxInput` selector owns the
   * live value from mount onwards, so parent updates to this prop
   * mid-session are intentionally ignored.
   */
  defaultLineEnding?: UartLineEnding;
  /**
   * WF-D: output box height in CSS pixels. The workbench stacks one
   * pane per UART plus an optional RTT pane in a single column, so a
   * two-UART board shrinks each box (200 → 150) to keep the stack on
   * screen without scrolling. Kept a prop rather than a CSS rule so the
   * caller that knows the port count owns the decision.
   */
  height?: number;
}

const DEFAULT_HEIGHT = 200;

function UartTerminalImpl({
  output,
  label = "UART0 Output",
  onSend,
  defaultLineEnding = "lf",
  height = DEFAULT_HEIGHT,
}: UartTerminalProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const [expanded, setExpanded] = useState(output.length > 0);
  const [unreadLines, setUnreadLines] = useState(0);
  const [hasUnread, setHasUnread] = useState(false);
  const userCollapsed = useRef(false);
  const atBottom = useRef(true);
  const previousOutput = useRef(output);

  const suffix = labelId(label);
  const paneId = `uart-pane-${suffix}`;
  const portName = label.replace(/ Output$/, "");

  // Output arrives asynchronously from the worker; disclosure and unread
  // state must follow each new chunk without waiting for a user action.
  useEffect(() => {
    const previous = previousOutput.current;
    previousOutput.current = output;
    if (!output) {
      if (previous) {
        userCollapsed.current = false;
        atBottom.current = true;
        // eslint-disable-next-line react-hooks/set-state-in-effect
        setExpanded(false);
        setUnreadLines(0);
        setHasUnread(false);
      }
      return;
    }
    if (output === previous) {
      const el = textareaRef.current;
      if (el && expanded && atBottom.current) el.scrollTop = el.scrollHeight;
      return;
    }
    if (!previous && !userCollapsed.current) setExpanded(true);
    if ((userCollapsed.current && !expanded) || (expanded && !atBottom.current)) {
      const added = output.startsWith(previous) ? output.slice(previous.length) : output;
      setUnreadLines((count) => count + (added.match(/\n/g) ?? []).length);
      setHasUnread(true);
    }
    const el = textareaRef.current;
    if (el && expanded && atBottom.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [output, expanded]);

  const displayed =
    output.length > MAX_LENGTH
      ? "...(truncated)\n" + output.slice(-MAX_LENGTH)
      : output;

  const outputAriaLabel = useMemo(() => `${label} (output)`, [label]);

  return (
    <div className="uart-pane">
      <button
        type="button"
        className="uart-disclosure"
        aria-expanded={expanded}
        aria-controls={paneId}
        onClick={() => {
          userCollapsed.current = expanded;
          setExpanded(!expanded);
          atBottom.current = true;
          if (!expanded) {
            setUnreadLines(0);
            setHasUnread(false);
          }
        }}
      >
        <span className="uart-label">{portName}</span>
        {!output && <span className="uart-empty">No output yet</span>}
        {hasUnread && <span className="uart-unread">New output{unreadLines > 0 ? `: ${unreadLines} ${unreadLines === 1 ? "line" : "lines"}` : ""}</span>}
      </button>
      {/*
        Kept mounted while collapsed (only `hidden`): unmounting would
        drop an unsent RX draft and the chosen line ending.
      */}
      <div id={paneId} hidden={!expanded}>
      <textarea
        ref={textareaRef}
        readOnly
        value={displayed}
        aria-label={outputAriaLabel}
        onScroll={(event) => {
          const el = event.currentTarget;
          atBottom.current = el.scrollHeight - el.clientHeight - el.scrollTop <= 2;
          if (atBottom.current) {
            setUnreadLines(0);
            setHasUnread(false);
          }
        }}
        style={{
          width: "100%",
          height,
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
      {onSend && (
        <UartRxInput
          label={portName}
          defaultLineEnding={defaultLineEnding}
          onSend={onSend}
        />
      )}
      </div>
    </div>
  );
}

/**
 * WF-D: memoised so a byte arriving on one UART does not re-render the
 * other port's terminal.
 *
 * This is only worth anything because the surrounding wiring keeps the
 * props referentially stable: `useEmulatorWorker` holds discrete state
 * per port (an untouched port's `output` string is identical across the
 * update) and the workbench builds one `onSend` closure per port once,
 * outside render. Either of those regressing to a fresh identity per
 * render would make `memo` a pure cost — see the isolation test in
 * `UartTerminal.test.tsx`.
 */
export const UartTerminal = memo(UartTerminalImpl);

/**
 * UI-7: lowercase / kebab-friendly identifier suffix for aria/id
 * plumbing. Just enough determinism so a11y tools see stable ids
 * without pulling in a UUID library.
 */
function labelId(label: string): string {
  return label.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
}

interface UartRxInputProps {
  label: string;
  /** UI-8 nit (9): initial-only snapshot; subsequent changes ignored. */
  defaultLineEnding: UartLineEnding;
  onSend: (data: Uint8Array) => void;
}

/**
 * UI-7: single-line input + Send button + line-ending selector.
 *
 * IME-safe: composition-start/end flags gate the Enter handler so a
 * mid-composition Enter (confirming Kanji conversion in Japanese IME)
 * never fires a send. `Shift+Enter` is a hard no-op — the input is a
 * one-line element, so there is no multi-line surface to interact
 * with. Empty input yields a no-op click as well (`onSend` is only
 * called with at least one byte, which matches the worker's
 * empty-buffer no-op).
 */
function UartRxInput({ label, defaultLineEnding, onSend }: UartRxInputProps) {
  const [text, setText] = useState("");
  const [ending, setEnding] = useState<UartLineEnding>(defaultLineEnding);
  const composingRef = useRef(false);
  const inputAriaLabel = `Send to ${label}`;

  const handleSend = () => {
    // Symmetric IME guard: the Enter keydown path already gates on
    // composingRef, but the Send button's onClick would otherwise fire
    // mid-composition (mouse click during Kanji candidate selection),
    // sending the pre-conversion input plus terminator.
    if (composingRef.current) return;
    const payload = text + LINE_ENDING_LITERAL[ending];
    if (payload.length === 0) return;
    onSend(new TextEncoder().encode(payload));
    setText("");
  };

  return (
    <div
      style={{
        display: "flex",
        gap: 6,
        alignItems: "center",
        marginTop: 4,
      }}
    >
      <label className="uart-send-field">
        <span>{inputAriaLabel}</span>
      <input
        type="text"
        value={text}
        aria-label={inputAriaLabel}
        placeholder="Type text and press Enter"
        onChange={(e) => setText(e.target.value)}
        onCompositionStart={() => {
          composingRef.current = true;
        }}
        onCompositionEnd={() => {
          composingRef.current = false;
        }}
        onKeyDown={(e) => {
          // Guard IME composition: browsers still deliver keydown
          // (keyCode 229 on legacy paths, `isComposing` on modern
          // ones) while the user is confirming a candidate. Both
          // signals covered so behaviour is consistent across
          // Chromium / Firefox / Safari.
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
        style={{
          width: "100%",
          fontFamily: "monospace",
          fontSize: 13,
          backgroundColor: "#1a1a1a",
          color: "#0f0",
          border: "1px solid #333",
          borderRadius: 4,
          padding: "6px 8px",
        }}
      />
      </label>
      <select
        aria-label="Line ending"
        value={ending}
        onChange={(e) => setEnding(e.target.value as UartLineEnding)}
        style={{
          fontFamily: "monospace",
          fontSize: 12,
          backgroundColor: "#1a1a1a",
          color: "#ccc",
          border: "1px solid #333",
          borderRadius: 4,
          padding: "6px 6px",
        }}
      >
        <option value="lf">LF</option>
        <option value="cr">CR</option>
        <option value="crlf">CRLF</option>
        <option value="none">None</option>
      </select>
      <button
        type="button"
        onClick={handleSend}
        style={{
          fontFamily: "monospace",
          fontSize: 12,
          backgroundColor: "#222",
          color: "#0f0",
          border: "1px solid #333",
          borderRadius: 4,
          padding: "6px 12px",
          cursor: "pointer",
        }}
      >
        Send
      </button>
    </div>
  );
}
