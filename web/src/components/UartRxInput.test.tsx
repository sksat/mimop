import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { UartRxInput } from "./UartRxInput";

describe("UART line input", () => {
  it("renders input, selector, and Send button when onSend is provided", () => {
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} />);
    expect(screen.getByLabelText("Send to UART0")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Send" }),
    ).toBeInTheDocument();
    expect(
      screen.getByLabelText("Line ending"),
    ).toBeInTheDocument();
  });

  it("sends payload with LF terminator by default on Enter", () => {
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} />);
    const input = screen.getByLabelText(
      "Send to UART0",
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
    render(<UartRxInput label="UART0" onSend={onSend} defaultLineEnding="cr" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d,
    ]);
  });

  it("sends payload with CRLF terminator when lineEnding='crlf'", () => {
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} defaultLineEnding="crlf" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d, 0x0a,
    ]);
  });

  it("sends payload with no terminator when lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} defaultLineEnding="none" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69,
    ]);
  });

  it("does not send when input is empty and lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} defaultLineEnding="none" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends only the terminator when input is empty and lineEnding is not 'none'", () => {
    // UI-7 spec: empty input with LF selected = send a lone \n (allow
    // firmware line-based protocols to receive blank lines).
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} defaultLineEnding="lf" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([0x0a]);
  });

  it("does not send while IME composition is active (onCompositionStart flag)", () => {
    // Japanese IME confirms candidates with Enter; the compositionstart
    // event flips a ref that must gate the send until compositionend.
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} />);
    const input = screen.getByLabelText("Send to UART0");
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
    render(<UartRxInput label="UART0" onSend={onSend} />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "a" } });
    fireEvent.keyDown(input, { key: "Enter", isComposing: true });
    expect(onSend).not.toHaveBeenCalled();
  });

  it("Send button click is a no-op while IME composition is active", () => {
    // Symmetric with the Enter-keydown guard: clicking Send mid-
    // composition (mouse click during Kanji candidate selection) would
    // otherwise transmit the pre-conversion input plus terminator.
    const onSend = vi.fn();
    render(<UartRxInput label="UART0" onSend={onSend} />);
    const input = screen.getByLabelText("Send to UART0");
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
    render(<UartRxInput label="UART0" onSend={onSend} />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(onSend).not.toHaveBeenCalled();
  });
});

it("rejects malformed bytes and sends corrected hex without a line ending", () => {
  const onSend = vi.fn();
  render(<UartRxInput label="UART0" hex onSend={onSend} />);
  const field = screen.getByLabelText("Send to UART0");
  fireEvent.change(field, { target: { value: "00 xy" } });
  fireEvent.click(screen.getByText("Send"));
  expect(onSend).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toBeVisible();
  fireEvent.change(field, { target: { value: "00 ff 0d" } });
  fireEvent.keyDown(field, { key: "Enter" });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(onSend).toHaveBeenCalledWith(Uint8Array.of(0, 255, 13));
});
