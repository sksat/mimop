import { render, screen, fireEvent } from "@testing-library/react";
import { describe, it, expect, vi } from "vitest";
import { BoardSelector } from "./Selector";

describe("BoardSelector", () => {
  it("renders all board options", () => {
    render(
      <BoardSelector board="pico" onChange={vi.fn()} disabled={false} />,
    );
    expect(screen.getByText("Raspberry Pi Pico")).toBeInTheDocument();
    expect(screen.getByText("Seeeduino XIAO RP2040")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Board" })).toBeInTheDocument();
  });

  it("selects the current board", () => {
    render(
      <BoardSelector board="xiao-rp2040" onChange={vi.fn()} disabled={false} />,
    );
    const select = screen.getByRole("combobox");
    expect(select).toHaveValue("xiao-rp2040");
  });

  it("calls onChange with the new board value", () => {
    const onChange = vi.fn();
    render(
      <BoardSelector board="pico" onChange={onChange} disabled={false} />,
    );
    fireEvent.change(screen.getByRole("combobox"), {
      target: { value: "xiao-rp2040" },
    });
    expect(onChange).toHaveBeenCalledWith("xiao-rp2040");
  });

  it("is disabled when disabled prop is true", () => {
    render(
      <BoardSelector board="pico" onChange={vi.fn()} disabled={true} />,
    );
    expect(screen.getByRole("combobox")).toBeDisabled();
  });
});
