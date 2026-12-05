import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { RecordedInputs } from "./RecordedInputs";
import type { RecordingState } from "../recording/log";

const recording: RecordingState = { status: "recording", truncated: false, driven: {}, entries: [{ tick: 1000, action: { kind: "gpio", pin: 3, level: "high" } }, { tick: 2000, action: { kind: "reset" } }] };
it("shows acknowledged entries and opens generated scenario", () => {
  const onOpen = vi.fn();
  render(<RecordedInputs board="pico" recording={recording} sysClkHz={1000000} endTick={3000} buttons={[]} enabled onButton={vi.fn()} onOpenScenario={onOpen} />);
  fireEvent.click(screen.getByText("Recorded inputs (2)"));
  expect(screen.getByText("GP3 high")).toBeTruthy();
  expect(screen.getByText("RESET")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Open as scenario" }));
  expect(onOpen.mock.calls[0][0]).toContain("s.gpio(3).set(true)");
});
it("blocks export and presents the reason", () => {
  render(<RecordedInputs board="pico" recording={{ ...recording, status: "invalid", reason: "time moved backwards" }} sysClkHz={1000000} endTick={3000} buttons={[]} enabled onButton={vi.fn()} />);
  fireEvent.click(screen.getByText("Recorded inputs (2)"));
  expect(screen.getByText("time moved backwards")).toBeTruthy();
  expect((screen.getByRole("button", { name: "Copy TOML" }) as HTMLButtonElement).disabled).toBe(true);
});

it("copies TOML and downloads a board-named file", async () => {
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const createObjectURL = vi.fn(() => "blob:recording");
  Object.defineProperty(URL, "createObjectURL", { configurable: true, value: createObjectURL });
  Object.defineProperty(URL, "revokeObjectURL", { configurable: true, value: vi.fn() });
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
  render(<RecordedInputs board="pico" recording={recording} sysClkHz={1000000} endTick={3000} buttons={[]} enabled onButton={vi.fn()} />);
  fireEvent.click(screen.getByText("Recorded inputs (2)"));
  fireEvent.click(screen.getByRole("button", { name: "Copy TOML" }));
  await vi.waitFor(() => expect(writeText).toHaveBeenCalledWith(expect.stringContaining("gpio = 3")));
  fireEvent.click(screen.getByRole("button", { name: "Download .toml" }));
  expect(createObjectURL).toHaveBeenCalled();
  expect(click).toHaveBeenCalled();
  click.mockRestore();
});

it("sends momentary button press and release", () => {
  const onButton = vi.fn();
  render(<RecordedInputs board="pico" recording={recording} sysClkHz={1000000} endTick={3000} buttons={["USER"]} enabled onButton={onButton} />);
  fireEvent.click(screen.getByText("Recorded inputs (2)"));
  const button = screen.getByRole("button", { name: "USER" });
  fireEvent.pointerDown(button);
  fireEvent.pointerLeave(button);
  expect(onButton.mock.calls).toEqual([["USER", true], ["USER", false]]);
});
