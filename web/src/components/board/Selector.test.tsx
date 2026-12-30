import { render, screen, fireEvent } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, it, expect, vi } from "vitest";
import { BOARDS } from "../../boards";
import { BoardSelector } from "./Selector";

describe("BoardSelector", () => {
  it("loads only the current image until opened, then groups all boards", () => {
    const { container } = render(<BoardSelector board="xiao-rp2040" onChange={vi.fn()} disabled={false} />);
    expect(container.querySelectorAll("img")).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Board: Seeed Studio XIAO RP2040" }));
    const list = screen.getByRole("listbox", { name: "Boards" });
    expect(list.querySelectorAll("img")).toHaveLength(BOARDS.length);
    expect(list.querySelector("svg")).toBeNull();
    expect(screen.getAllByRole("group").map(g => g.getAttribute("aria-label"))).toEqual(["RP2040 and RP2350", "STM32", "WCH", "Nordic", "AVR"]);
    for (const board of BOARDS) {
      expect(screen.getByRole("option", { name: board.displayName, selected: board.id === "xiao-rp2040" })).toBeDefined();
    }
  });

  it("moves focus separately from selection and returns it on dismissal", async () => {
    const onChange = vi.fn();
    const user = userEvent.setup();
    render(<BoardSelector board="pico" onChange={onChange} disabled={false} />);
    const button = screen.getByRole("button");
    button.focus();
    await user.keyboard(" {ArrowRight}{Escape}");
    expect(button).toHaveFocus();
    expect(onChange).not.toHaveBeenCalled();
    await user.keyboard("{Enter}{ArrowRight}{ArrowRight}");
    expect(screen.getByRole("option", { name: "Seeed Studio XIAO RP2040", selected: false })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onChange).toHaveBeenCalledWith("xiao-rp2040");
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("cannot open while disabled", () => {
    render(<BoardSelector board="pico" onChange={vi.fn()} disabled />);
    expect(screen.getByRole("button")).toBeDisabled();
  });
});
