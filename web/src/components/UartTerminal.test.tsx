import { render, screen } from "@testing-library/react";
import { describe, it, expect } from "vitest";
import { UartTerminal } from "./UartTerminal";

describe("UartTerminal", () => {
  it("renders UART0 Output label", () => {
    render(<UartTerminal output="" />);
    expect(screen.getByText("UART0 Output")).toBeInTheDocument();
  });

  it("shows output text in textarea", () => {
    render(<UartTerminal output="Hello, world!" />);
    const textarea = screen.getByRole("textbox");
    expect(textarea).toHaveValue("Hello, world!");
  });

  it("textarea is readonly", () => {
    render(<UartTerminal output="test" />);
    const textarea = screen.getByRole("textbox");
    expect(textarea).toHaveAttribute("readonly");
  });

  it("truncates when output exceeds 100,000 chars", () => {
    const longOutput = "x".repeat(150_000);
    render(<UartTerminal output={longOutput} />);
    const textarea = screen.getByRole("textbox");
    const value = (textarea as HTMLTextAreaElement).value;
    expect(value.startsWith("...(truncated)\n")).toBe(true);
    // The displayed value should be the prefix + last 100,000 chars
    expect(value.length).toBe("...(truncated)\n".length + 100_000);
  });

  it("does not truncate when output is within limit", () => {
    const output = "a".repeat(100_000);
    render(<UartTerminal output={output} />);
    const textarea = screen.getByRole("textbox");
    expect(textarea).toHaveValue(output);
  });
});
