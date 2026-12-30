import { memo, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import type { TerminalPort } from "../terminal/session";

const TRUNCATED = "...(truncated)\n";

export type UartLineEnding = "lf" | "cr" | "crlf" | "none";

const LINE_ENDING_LITERAL: Record<UartLineEnding, string> = {
  lf: "\n",
  cr: "\r",
  crlf: "\r\n",
  none: "",
};

interface UartTerminalProps {
  output: TerminalPort;
  label?: string;
  /**
   * UI-7: optional TX callback. When provided, the component renders a
   * single-line input + Send button + line-ending selector below the
   * readonly output. Absent — the historical readonly-only shape used
   * for RTT/defmt output where the device has no RX path.
   */
  onSend?: (data: Uint8Array) => void;
  inputDisabled?: boolean;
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
   * multi-UART board shrinks each box (200 → 150) to keep the stack on
   * screen without scrolling. Kept a prop rather than a CSS rule so the
   * caller that knows the port count owns the decision.
   */
  height?: number;
  hideEmpty?: boolean;
}

const DEFAULT_HEIGHT = 200;

function UartTerminalImpl({
  output,
  label = "UART0 Output",
  onSend,
  inputDisabled = false,
  defaultLineEnding = "lf",
  height = DEFAULT_HEIGHT,
  hideEmpty,
}: UartTerminalProps) {
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const summary = useSyncExternalStore(output.observe, output.snapshot);
  const { hasOutput, hasUnread, unreadLines } = summary;
  const [choice, setChoice] = useState<{ epoch: number; open: boolean }>();
  const expanded = choice?.epoch === summary.epoch ? choice.open : hasOutput;
  const atBottom = useRef(true);
  const paneId = `uart-pane-${labelId(label)}`;
  const portName = label.replace(/ Output$/, "");
  const visible = !hideEmpty || hasOutput;

  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    const decoder = new TextDecoder();
    const initial = decoder.decode(output.bytes(), { stream: true });
    let prefix = output.truncated ? TRUNCATED.length : 0;
    let trailingCR = initial.endsWith("\r");
    let pending = "";
    let frame: number | undefined;
    el.value = (prefix ? TRUNCATED : "") + initial;
    // Reading the scroll height lays out the whole text, so do it once per frame.
    const flush = () => {
      frame = undefined;
      const top = el.scrollTop;
      el.setRangeText(pending, el.textLength, el.textLength, "preserve");
      pending = "";
      if (output.truncated) {
        el.setRangeText(TRUNCATED, 0, Math.max(prefix, el.textLength - output.limit), "preserve");
        prefix = TRUNCATED.length;
      }
      el.scrollTop = atBottom.current ? el.scrollHeight : top;
    };
    const cancel = () => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      pending = "";
    };
    const unsubscribe = output.subscribe(data => {
      if (data === null) {
        decoder.decode();
        cancel();
        el.value = "";
        prefix = 0;
        trailingCR = false;
        atBottom.current = true;
        return;
      }
      const chunk = decoder.decode(data, { stream: true });
      // Textareas normalize CRLF even when the pair spans worker messages.
      const text = trailingCR && chunk.startsWith("\n") ? chunk.slice(1) : chunk;
      trailingCR = chunk.endsWith("\r");
      // A hidden tab gets no frames.
      pending = (pending + text).slice(-output.limit);
      frame ??= requestAnimationFrame(flush);
    });
    return () => {
      unsubscribe();
      cancel();
    };
  }, [output, visible]);

  useLayoutEffect(() => {
    const el = textareaRef.current;
    if (!el || !expanded) return;
    const follow = () => {
      if (atBottom.current) el.scrollTop = el.scrollHeight;
    };
    follow();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(follow);
    observer.observe(el);
    return () => observer.disconnect();
  }, [expanded, visible]);

  if (!visible) return null;

  return (
    <div className="uart-pane">
      <button
        type="button"
        className="uart-disclosure"
        aria-expanded={expanded}
        aria-controls={paneId}
        onClick={() => {
          setChoice({ epoch: summary.epoch, open: !expanded });
          atBottom.current = true;
          output.follow(!expanded);
        }}
      >
        <span className="uart-label">{portName}</span>
        {!hasOutput && <span className="uart-empty">No output yet</span>}
        {hasUnread && (
          <span className="uart-unread">
            New output
            {unreadLines > 0 &&
              `: ${unreadLines} ${unreadLines === 1 ? "line" : "lines"}`}
          </span>
        )}
      </button>
      {/*
        Kept mounted while collapsed (only `hidden`): unmounting would
        drop an unsent RX draft and the chosen line ending.
      */}
      <div id={paneId} hidden={!expanded}>
        <textarea
          ref={textareaRef}
          rows={1}
          className="uart-output"
          readOnly
          aria-label={`${label} (output)`}
          onScroll={(event) => {
            const el = event.currentTarget;
            atBottom.current =
              el.scrollHeight - el.clientHeight - el.scrollTop <= 2;
            output.follow(atBottom.current);
          }}
          style={{ height }}
        />
        {onSend && (
          <UartRxInput
            label={portName}
            defaultLineEnding={defaultLineEnding}
            onSend={onSend}
            disabled={inputDisabled}
          />
        )}
      </div>
    </div>
  );
}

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
  disabled: boolean;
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
function UartRxInput({ label, defaultLineEnding, onSend, disabled }: UartRxInputProps) {
  const [text, setText] = useState("");
  const [ending, setEnding] = useState<UartLineEnding>(defaultLineEnding);
  const composingRef = useRef(false);
  const inputAriaLabel = `Send to ${label}`;

  const handleSend = () => {
    // Symmetric IME guard: the Enter keydown path already gates on
    // composingRef, but the Send button's onClick would otherwise fire
    // mid-composition (mouse click during Kanji candidate selection),
    // sending the pre-conversion input plus terminator.
    if (disabled || composingRef.current) return;
    const payload = text + LINE_ENDING_LITERAL[ending];
    if (payload.length === 0) return;
    onSend(new TextEncoder().encode(payload));
    setText("");
  };

  return (
    <div className="uart-rx-row">
      <label className="uart-send-field">
        <span>{inputAriaLabel}</span>
        <input
          type="text"
          disabled={disabled}
          value={text}
          aria-label={inputAriaLabel}
          placeholder="Type text and press Enter"
          className="uart-rx-text"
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
