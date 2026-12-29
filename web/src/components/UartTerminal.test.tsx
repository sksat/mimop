import { TerminalPort } from "../terminal/session";
import { act, render, screen, fireEvent, waitFor } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { UartTerminal } from "./UartTerminal";

function seeded(text: string) {
  const port = new TerminalPort();
  port.append(text);
  return port;
}

describe("output disclosure", () => {
  it("disables UART input during a scenario without discarding the draft", () => {
    const onSend = vi.fn();
    const port = seeded("ready");
    const { rerender } = render(<UartTerminal output={port} onSend={onSend} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Send to UART0" }), { target: { value: "draft" } });
    rerender(<UartTerminal output={port} onSend={onSend} inputDisabled />);
    expect(screen.getByRole("textbox", { name: "Send to UART0" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
    expect(screen.getByRole("combobox", { name: "Line ending" })).toBeDisabled();
    rerender(<UartTerminal output={port} onSend={onSend} />);
    expect(screen.getByRole("textbox", { name: "Send to UART0" })).toHaveValue("draft");
  });
  it("starts empty and collapsed, then expands on first output", async () => {
    const port = seeded("");
    render(<UartTerminal output={port} onSend={vi.fn()} />);
    const toggle = screen.getByRole("button", { name: /UART0/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText("No output yet")).toBeVisible();
    expect(screen.queryByRole("textbox", { name: /output/ })).not.toBeInTheDocument();
    act(() => port.append("hello\n"));
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    await waitFor(() => expect(screen.getByRole("textbox", { name: "UART0 Output (output)" })).toHaveValue("hello\n"));
  });

  it("keeps a user-collapsed port closed, counts unread lines, and clears on expand", async () => {
    const port = seeded("first\n");
    render(<UartTerminal output={port} />);
    const toggle = screen.getByRole("button", { name: /UART0/ });
    fireEvent.click(toggle);
    act(() => port.append("second\nthird\n"));
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByText(/New output: 2 lines/)).toBeVisible();
    fireEvent.click(toggle);
    expect(screen.queryByText(/New output:/)).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("textbox", { name: "UART0 Output (output)" })).toHaveValue("first\nsecond\nthird\n"));
  });

  it("lays out the text once per frame however many chunks arrive", async () => {
    const port = seeded("start\n");
    render(<UartTerminal output={port} />);
    const box = screen.getByRole("textbox", { name: "UART0 Output (output)" });
    const height = vi.fn(() => 500);
    Object.defineProperty(box, "scrollHeight", { configurable: true, get: height });
    act(() => { for (let i = 0; i < 100; i++) port.append("x"); });
    expect(height).not.toHaveBeenCalled();
    await waitFor(() => expect(box).toHaveValue("start\n" + "x".repeat(100)));
    expect(height).toHaveBeenCalledTimes(1);
  });

  it("drops output still waiting for a frame when the session resets", async () => {
    const port = seeded("old\n");
    render(<UartTerminal output={port} />);
    act(() => { port.append("late\n"); port.reset(1); port.append("new\n"); });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "UART0 Output (output)" })).toHaveValue("new\n"));
  });

  it("counts one line split across three worker updates", async () => {
    const port = seeded("start\n");
    render(<UartTerminal output={port} />);
    fireEvent.click(screen.getByRole("button", { name: /UART0/ }));
    act(() => port.append("ab"));
    expect(screen.getByRole("button", { name: /UART0/ })).toHaveTextContent("New output");
    act(() => port.append("cd"));
    act(() => port.append("ef\n"));
    expect(await screen.findByText("New output: 1 line")).toBeVisible();
  });

  it("marks a partial line as new output without a line count", () => {
    const port = seeded("start\n");
    render(<UartTerminal output={port} />);
    fireEvent.click(screen.getByRole("button", { name: /UART0/ }));
    act(() => port.append("partial"));
    expect(screen.getByRole("button", { name: /UART0/ })).toHaveTextContent("New output");
    expect(screen.getByRole("button", { name: /UART0/ })).not.toHaveTextContent(/New output:/);
  });

  it("preserves a scrolled-up position and marks new output unread", async () => {
    const port = seeded("first\n");
    render(<UartTerminal output={port} />);
    const box = screen.getByRole("textbox", { name: "UART0 Output (output)" });
    Object.defineProperties(box, {
      scrollHeight: { configurable: true, value: 500 },
      clientHeight: { configurable: true, value: 100 },
    });
    box.scrollTop = 100;
    fireEvent.scroll(box);
    act(() => port.append("second\n"));
    await waitFor(() => expect(box).toHaveValue("first\nsecond\n"));
    expect(box.scrollTop).toBe(100);
    expect(screen.getByText(/New output: 1 line/)).toBeVisible();
    box.scrollTop = 400;
    fireEvent.scroll(box);
    expect(screen.queryByText(/New output:/)).not.toBeInTheDocument();
  });

  it("labels the send controls", () => {
    render(<UartTerminal output={seeded("ready")} onSend={vi.fn()} />);
    expect(screen.getByRole("textbox", { name: "Send to UART0" })).toHaveAttribute("placeholder", "Type text and press Enter");
    expect(screen.getByRole("combobox", { name: "Line ending" })).toBeVisible();
  });
});

describe("UartTerminal", () => {
  it("renders UART0 Output label", () => {
    render(<UartTerminal output={seeded("ready")} />);
    expect(screen.getByRole("button", { name: /UART0/ })).toBeInTheDocument();
  });

  it("shows output text in the output textarea", () => {
    // UI-7: two textboxes may exist (output + optional input); target
    // the output specifically via its accessible name so this test
    // remains stable when the input UI is present.
    render(<UartTerminal output={seeded("Hello, world!")} />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveValue("Hello, world!");
  });

  it("output textarea is readonly", () => {
    render(<UartTerminal output={seeded("test")} />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveAttribute("readonly");
  });

  it("truncates when output exceeds 100,000 chars", () => {
    const longOutput = "x".repeat(150_000);
    render(<UartTerminal output={seeded(longOutput)} />);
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
    render(<UartTerminal output={seeded(output)} />);
    const textarea = screen.getByLabelText("UART0 Output (output)");
    expect(textarea).toHaveValue(output);
  });

  // ---- UI-7: RX input UI ----

  it("does not render input UI when onSend is omitted (RTT case)", () => {
    render(<UartTerminal output={seeded("rtt content")} label="RTT Output" />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} defaultLineEnding="cr" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d,
    ]);
  });

  it("sends payload with CRLF terminator when lineEnding='crlf'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} onSend={onSend} defaultLineEnding="crlf" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69, 0x0d, 0x0a,
    ]);
  });

  it("sends payload with no terminator when lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} onSend={onSend} defaultLineEnding="none" />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([
      0x68, 0x69,
    ]);
  });

  it("does not send when input is empty and lineEnding='none'", () => {
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} onSend={onSend} defaultLineEnding="none" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(onSend).not.toHaveBeenCalled();
  });

  it("sends only the terminator when input is empty and lineEnding is not 'none'", () => {
    // UI-7 spec: empty input with LF selected = send a lone \n (allow
    // firmware line-based protocols to receive blank lines).
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} onSend={onSend} defaultLineEnding="lf" />);
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(Array.from(onSend.mock.calls[0][0] as Uint8Array)).toEqual([0x0a]);
  });

  it("does not send while IME composition is active (onCompositionStart flag)", () => {
    // Japanese IME confirms candidates with Enter; the compositionstart
    // event flips a ref that must gate the send until compositionend.
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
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
    render(<UartTerminal output={seeded("ready")} onSend={onSend} />);
    const input = screen.getByLabelText("Send to UART0");
    fireEvent.change(input, { target: { value: "hi" } });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(onSend).not.toHaveBeenCalled();
  });

  // ---- WF-D: stacked panes ----

  it("defaults the output box to 200px", () => {
    render(<UartTerminal output={seeded("ready")} />);
    expect(screen.getByLabelText("UART0 Output (output)")).toHaveStyle({
      height: "200px",
    });
  });

  it("honours an explicit height so stacked panes fit one column", () => {
    render(<UartTerminal output={seeded("ready")} height={150} />);
    expect(screen.getByLabelText("UART0 Output (output)")).toHaveStyle({
      height: "150px",
    });
  });

  it("labels every aria hook from the port-specific label", () => {
    // WF-D: with two panes mounted at once, "UART0 Output (output)" is
    // the only thing separating them for a screen reader or a
    // Playwright locator. A hardcoded label would make both panes
    // ambiguous.
    const onSend = vi.fn();
    render(<UartTerminal output={seeded("ready")} label="UART1 Output" onSend={onSend} />);
    expect(screen.getByLabelText("UART1 Output (output)")).toBeInTheDocument();
    expect(screen.getByLabelText("Send to UART1")).toBeInTheDocument();
    expect(screen.getByLabelText("Line ending")).toBeInTheDocument();
  });

  it("still shows new output through the memo boundary", async () => {
    // WF-D: the component is wrapped in `memo`. The regression that
    // buys is a terminal frozen on stale text — e.g. if someone ever
    // adds a custom comparator that forgets `output`. Cheap to assert,
    // catastrophic to miss.
    const port = seeded("first");
    render(<UartTerminal output={port} />);
    expect(screen.getByLabelText("UART0 Output (output)")).toHaveValue("first");

    act(() => port.append(" second"));
    await waitFor(() => expect(screen.getByLabelText("UART0 Output (output)")).toHaveValue(
      "first second",
    ));
  });

  it("keeps the RX input draft across a parent re-render", () => {
    // The other half of the memo bargain: a byte arriving on a
    // *different* UART re-renders the workbench, and the user's
    // half-typed line in this pane must survive it. (This asserts the
    // state is preserved, not that React bailed out — the bail-out
    // itself is not observable from the DOM.)
    const onSend = vi.fn();
    const port = seeded("steady");
    const { rerender } = render(
      <UartTerminal output={port} onSend={onSend} />,
    );
    fireEvent.change(screen.getByLabelText("Send to UART0"), {
      target: { value: "draft" },
    });

    rerender(<UartTerminal output={port} onSend={onSend} />);

    expect(screen.getByLabelText("Send to UART0")).toHaveValue(
      "draft",
    );
  });

  it("keeps an unsent draft and line ending across collapse", () => {
    render(<UartTerminal output={seeded("ready\n")} onSend={vi.fn()} />);
    const input = screen.getByRole("textbox", { name: "Send to UART0" });
    fireEvent.change(input, { target: { value: "half a comm" } });
    const toggle = screen.getByRole("button", { name: /^UART0/ });
    fireEvent.click(toggle);
    fireEvent.click(toggle);
    expect(screen.getByRole("textbox", { name: "Send to UART0" })).toHaveValue(
      "half a comm",
    );
  });
});
