import { fireEvent, render, screen, within } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import type { Board } from "../wasm";
import { ConnectedComponents } from "./ConnectedComponents";

const button = "button,pin=GP7,name=A";
const led = "led,pin=GP2,name=D";
const flash = "w25q16,sck=PA5,mosi=PA7,miso=PA6,cs=PA4,spi=1";

function setup(specs: string[], extra: { board?: Board; disabledReason?: string; live?: object } = {}) {
  const onChange = vi.fn();
  const onDrive = vi.fn();
  const projects = [{}, {}];
  const view = (components: string[], error?: string, project = 0) => <ConnectedComponents board={extra.board ?? "pico"} running canvas={{ current: null }}
    componentStatus={extra.live ? [{ index: 0, spec: specs[0], instance: "SPI1", routed: true, everRouted: true, selected: false, ...extra.live }] : []}
    config={{ components, controlPins: { GP7: 7, GP2: 2 } }} input={{ onDrive, driven: new Map([[7, "low"]]), enabled: true }}
    gpio={{ pinCount: 30, outputLo: 4, outputEnableLo: 4 }} editing={{ project: projects[project], disabledReason: extra.disabledReason, error, onChange }} />;
  const { rerender } = render(view(specs));
  return { onChange, onDrive, update: (next: string[], error?: string, project?: number) => rerender(view(next, error, project)) };
}
const open = (name: string) => fireEvent.click(screen.getByRole("button", { name: `${name} properties` }));
const edit = () => fireEvent.click(screen.getByRole("button", { name: "Edit" }));
const panel = (name: string) => screen.getByRole("dialog", { name: `${name} properties` });

it("opens with a click and shows the pins and the state", () => {
  setup([button, led]);
  open("A");
  expect(panel("Push button A")).toHaveTextContent("StatePressed");
  expect(panel("Push button A")).toHaveTextContent("When pressedConnects to GND (low)PinGP7");
  expect(panel("Push button A")).toHaveTextContent("--component 'button,pin=GP7,name=A'");
  open("D");
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(panel("LED D")).toHaveTextContent("StateOn");
  fireEvent.click(screen.getByRole("button", { name: "Close properties" }));
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("stays closed while the user operates a control", () => {
  const { onDrive } = setup(["button,pin=GP2,name=A"]);
  const control = document.querySelector<HTMLElement>(".component button")!;
  fireEvent.pointerDown(control, { pointerId: 1 });
  fireEvent.click(control);
  expect(onDrive).toHaveBeenCalledWith(2, "low");
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("leaves the focus to the joystick keys after a click, and takes it after Enter", () => {
  const { onDrive } = setup(["joystick,up=GP2,down=GP3,left=GP4,right=GP5,press=GP7,name=S"]);
  open("S");
  const group = screen.getByRole("group", { name: "Connected components" });
  expect(group).toHaveFocus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(onDrive).toHaveBeenCalledWith(2, "low");
  fireEvent.keyDown(document, { key: "Escape" });
  const title = screen.getByRole("button", { name: "S properties" });
  title.focus();
  fireEvent.keyDown(title, { key: "Enter" });
  expect(panel("5-way joystick S")).toHaveFocus();
  fireEvent.keyDown(document, { key: "Escape" });
  expect(title).toHaveFocus();
});

it("changes only what the user edits", () => {
  const { onChange, update } = setup([flash, "24c02@0x50,scl=PB6,sda=PB7"], { board: "blue-pill", live: {} });
  open("Flash memory");
  const dialog = panel("Flash memory (W25Q16)");
  expect(dialog).toHaveTextContent("ControllerSPI1");
  expect(dialog).toHaveTextContent("Chip selectInactive");
  edit();
  expect(within(dialog).getByRole("button", { name: "Apply" })).toBeDisabled();
  fireEvent.change(within(dialog).getByLabelText("CS"), { target: { value: "PB0" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
  const moved = flash.replace("cs=PA4", "cs=PB0");
  expect(onChange).toHaveBeenLastCalledWith([moved, "24c02@0x50,scl=PB6,sda=PB7"], { from: flash, to: moved });
  update([moved, "24c02@0x50,scl=PB6,sda=PB7"]);
  expect(within(panel("Flash memory (W25Q16)")).getByLabelText("CS")).toHaveValue("PB0");
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  fireEvent.click(screen.getByRole("button", { name: "Remove" }));
  expect(onChange).toHaveBeenLastCalledWith(["24c02@0x50,scl=PB6,sda=PB7"]);
});

it("keeps the panel open with the reason when the board refuses a change", () => {
  const { onChange, update } = setup([led]);
  open("D");
  edit();
  fireEvent.change(screen.getByLabelText("Lights when the pin is"), { target: { value: "low" } });
  fireEvent.click(screen.getByRole("button", { name: "Apply" }));
  expect(onChange).toHaveBeenLastCalledWith([led + ",active=low"], { from: led, to: led + ",active=low" });
  update([led], "GP2 is in use");
  expect(screen.getByRole("alert")).toHaveTextContent("GP2 is in use");
  update(["button,pin=GP2,name=Z"]);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("shows the settings but locks them while the firmware runs", () => {
  setup([button], { disabledReason: "Pause before changing components" });
  open("A");
  expect(screen.getByRole("button", { name: "Remove" })).toBeDisabled();
  edit();
  expect(screen.getByLabelText("Name")).toBeDisabled();
  expect(screen.getByText("Pause before changing components")).toBeVisible();
});

it("shows the settings of a display with their defaults", () => {
  setup(["st7789,sck=GP18,mosi=GP19,dc=GP16,cs=GP17,height=135"]);
  open("Color display");
  expect(panel("Color display (ST7789)")).toHaveTextContent("Width240Height135X offset0");
  edit();
  expect(screen.getByLabelText("RST")).toHaveDisplayValue("Not connected");
});

it("keeps the controller that the spec names, and can leave CS open", () => {
  const { onChange } = setup([flash], { board: "blue-pill" });
  open("Flash memory");
  edit();
  const dialog = panel("Flash memory (W25Q16)");
  const apply = () => fireEvent.click(within(dialog).getByRole("button", { name: "Apply" }));
  fireEvent.change(within(dialog).getByLabelText("SCK"), { target: { value: "PB3" } });
  apply();
  const moved = flash.replace("sck=PA5", "sck=PB3");
  expect(onChange).toHaveBeenLastCalledWith([moved], { from: flash, to: moved });
  fireEvent.change(within(dialog).getByLabelText("SCK"), { target: { value: "PA5" } });
  fireEvent.change(within(dialog).getByLabelText("CS"), { target: { value: "" } });
  fireEvent.change(within(dialog).getByLabelText("SPI controller"), { target: { value: "" } });
  apply();
  const withoutCs = "w25q16,sck=PA5,mosi=PA7,miso=PA6";
  expect(onChange).toHaveBeenLastCalledWith([withoutCs], { from: flash, to: withoutCs });
});

it("closes when another project brings the same component", () => {
  const { update } = setup([button]);
  open("A");
  edit();
  update([button], undefined, 1);
  expect(screen.queryByRole("dialog")).toBeNull();
});
