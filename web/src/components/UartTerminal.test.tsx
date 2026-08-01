import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { UartTerminal } from "./UartTerminal";

describe("UartTerminal", () => {
  it("renders UART0 Output label", () => {
    render(<UartTerminal output="" />);
    expect(screen.getByText("UART0 Output")).toBeInTheDocument();
  });

  it("shows output text in the output textarea", () => {
    // UI-7: two textboxes may exist (output + optional input); target
    // the output specifically via its accessible name so this test
    // remains stable when the input UI is present.
    render(<UartTerminal output="Hello, world!" />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveValue("Hello, world!");
  });

  it("output textarea is readonly", () => {
    render(<UartTerminal output="test" />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveAttribute("readonly");
  });

  it("truncates when output exceeds 100,000 chars", () => {
    const longOutput = "x".repeat(150_000);
    render(<UartTerminal output={longOutput} />);
    const textarea = screen.getByLabelText(
      "UART0 Output (output)",
    ) as HTMLTextAreaElement;
    const value = textarea.value;
    expect(value.startsWith("...(truncated)\n")).toBe(true);
    // The displayed value should be the prefix + last 100,000 chars
    expect(value.length).toBe("...(truncated)\n".length + 100_000);
  });

  it("does not truncate when output is within limit", () => {
    const output = "a".repeat(100_000);
    render(<UartTerminal output={output} />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveValue(output);
  });

  // ---- UI-7: RX input UI ----

  it("does not render input UI when onSend is omitted (RTT case)", () => {
    render(<UartTerminal output="rtt content" label="RTT Output" />);
    // No input textbox, no Send button, no line-ending selector.
    expect(
      screen.queryByLabelText("RTT Output (RX input)"),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Send" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByLabelText("RTT Output line ending"),
    ).not.toBeInTheDocument();
  });

  it("renders input, selector, and Send button when onSend is provided", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    expect(screen.getByLabelText("UART0 Output (RX input)")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Send" }),
    ).toBeInTheDocument();
    expect(
      screen.getByLabelText("UART0 Output line ending"),
    ).toBeInTheDocument();
  });

  it("sends payload with LF terminator by default on Enter", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    const input = screen.getByLabelText(
      "UART0 Output (RX input)",
    ) as HTMLInputElement;
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSend).toHaveBeenCalledTimes(1);
    const arg = onSend.mock.calls[0][0] as Uint8Array;
    expect(Array.from(arg)).toEqual([0x68, 0x69, 0x0a]);
    // Input cleared post-send.
    expect(input.value).toBe("");
  });

  it("sends payload with CR terminator when lineEnding='cr'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} defaultLineEnding="cr" />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d,
    ]);
  });

  it("sends payload with CRLF terminator when lineEnding='crlf'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} defaultLineEnding="crlf" />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d, 0x0a,
    ]);
  });

  it("sends payload with no terminator when lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} defaultLineEnding="none" />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69,
    ]);
  });

  it("does not send when input is empty and lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} defaultLineEnding="none" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends only the terminator when input is empty and lineEnding is not 'none'", () => {
    // UI-7 spec: empty input with LF selected = send a lone \n (allow
    // firmware line-based protocols to receive blank lines).
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} defaultLineEnding="lf" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([0x0a]);
  });

  it("does not send while IME composition is active (onCompositionStart flag)", () => {
    // Japanese IME confirms candidates with Enter; the compositionstart
    // event flips a ref that must gate the send until compositionend.
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "にほんご" } });
    fireEvent.compositionStart(input);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.compositionEnd(input);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("does not send while native isComposing is true even without onCompositionStart", () => {
    // Modern browsers set KeyboardEvent.isComposing=true even before
    // the compositionstart event fires for the very first keystroke.
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "a" } });
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(onSend).not.toHaveBeenCalled();
  });

  it("Send button click is a no-op while IME composition is active", () => {
    // Symmetric with the Enter-keydown guard: clicking Send mid-
    // composition (mouse click during Kanji candidate selection) would
    // otherwise transmit the pre-conversion input plus terminator.
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "にほんご" } });
    fireEvent.compositionStart(input);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onSend).not.toHaveBeenCalled();
    fireEvent.compositionEnd(input);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onSend).toHaveBeenCalledTimes(1);
  });

  it("Shift+Enter does not send", () => {
    const onSend = vi.fn();
    render(<UartTerminal output="" onSend={onSend} />);
    const input = screen.getByLabelText("UART0 Output (RX input)");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(onSend).not.toHaveBeenCalled();
  });
});
