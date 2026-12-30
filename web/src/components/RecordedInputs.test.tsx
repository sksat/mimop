import { fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { RecordedInputs } from "./RecordedInputs";
import type { RecordingState } from "../recording/log";

const recording: RecordingState = { status: "recording", truncated: false, driven: {}, analog: {}, ethernet: false, entries: [{ tick: 1000, action: { kind: "gpio", pin: 3, level: "high" } }, { tick: 2000, action: { kind: "reset" } }] };
it("shows acknowledged entries and opens generated scenario", () => {
  const onOpen = vi.fn();
  render(<RecordedInputs board="pico" recording={recording} sysClkHz={1000000} endTick={3000} buttons={[]} enabled onButton={vi.fn()} onOpenScenario={onOpen} />);
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
  expect(screen.getByText("GP3 high")).toBeTruthy();
  expect(screen.getByText("RESET")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Open as scenario" }));
  expect(onOpen.mock.calls[0][0]).toContain("s.gpio(3).set(true)");
  expect(onOpen.mock.calls[0][0]).toContain("await at(3000n); // 3ms (end of recording)");
});
it("blocks all exports while running", () => {
  render(<RecordedInputs board="pico" recording={recording} sysClkHz={1000000} endTick={3000} running buttons={[]} enabled onButton={vi.fn()} onOpenScenario={vi.fn()} />);
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
  expect(screen.getByText("Recorded inputs (2) · recording")).toBeTruthy();
  expect(screen.getByText("Pause to export the recording")).toBeTruthy();
  for (const name of ["Copy TOML", "Download .toml", "Open as scenario"]) expect((screen.getByRole("button", { name }) as HTMLButtonElement).disabled).toBe(true);
});
it("shows invalid and truncated status in the collapsed summary", () => {
  const props = { board: "pico" as const, sysClkHz: 1000000, endTick: 3000, buttons: [], enabled: true, onButton: vi.fn() };
  const view = render(<RecordedInputs {...props} recording={{ ...recording, status: "invalid" }} />);
  expect(screen.getByText("Recorded inputs (2) · invalid")).toBeTruthy();
  view.rerender(<RecordedInputs {...props} recording={{ ...recording, truncated: true }} />);
  expect(screen.getByText("Recorded inputs (2) · truncated")).toBeTruthy();
});
it("releases a held board button when disabled", () => {
  const onButton = vi.fn();
  const props = { board: "pico" as const, recording, sysClkHz: 1000000, endTick: 3000, buttons: ["USER"], onButton };
  const view = render(<RecordedInputs {...props} enabled />);
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
  fireEvent.pointerDown(screen.getByRole("button", { name: "USER" }));
  view.rerender(<RecordedInputs {...props} enabled={false} />);
  expect(onButton.mock.calls).toEqual([["USER", true], ["USER", false]]);
});
it("blocks export and presents the reason", () => {
  render(<RecordedInputs board="pico" recording={{ ...recording, status: "invalid", reason: "time moved backwards" }} sysClkHz={1000000} endTick={3000} buttons={[]} enabled onButton={vi.fn()} />);
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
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
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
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
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
  const button = screen.getByRole("button", { name: "USER" });
  fireEvent.pointerDown(button);
  fireEvent.pointerLeave(button);
  expect(onButton.mock.calls).toEqual([["USER", true], ["USER", false]]);
});

it.each(["nucleo-f411re", "nucleo-f446re", "nucleo-l476rg", "nucleo-g071rb", "nucleo-h743zi2", "nucleo-h753zi"] as const)("does not duplicate buttons owned by the Nucleo drawing on %s", (board) => {
  render(<RecordedInputs board={board} recording={recording} sysClkHz={16000000} endTick={3000} buttons={["B1"]} enabled onButton={vi.fn()} />);
  fireEvent.click(screen.getByText(/Recorded inputs \(2\)/));
  expect(screen.queryByRole("button", { name: "B1" })).toBeNull();
});

it("shows USB actions and offers only lossless replay", () => {
  const entries: RecordingState["entries"] = [
    {tick:0, action:{kind:"usb_cable",plugged:true}},
    {tick:1, action:{kind:"usb_serial",bytes:[65,10]}},
    {tick:2, action:{kind:"usb_cable",plugged:false}},
  ];
  render(<RecordedInputs board="pico" recording={{...recording,entries}} sysClkHz={1000000} endTick={3}
    buttons={[]} enabled onButton={vi.fn()} onOpenScenario={vi.fn()} />);
  fireEvent.click(screen.getByText(/Recorded inputs \(3\)/));
  expect(screen.getByText("USB cable plugged in")).toBeVisible();
  expect(screen.getByText('USB "A\\n"')).toBeVisible();
  expect(screen.getByText("USB cable unplugged")).toBeVisible();
  expect(screen.getByRole("button", {name:"Copy TOML"})).toBeEnabled();
  expect(screen.getByRole("button", {name:"Open as scenario"})).toBeDisabled();
});
