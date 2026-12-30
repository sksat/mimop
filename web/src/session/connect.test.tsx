import { act, fireEvent, render, screen, renderHook } from "@testing-library/react";
import { it, expect, vi } from "vitest";
import App from "../App";
import { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import { FakeTransport } from "./fake";
import type { ConnectSnapshot } from "./transport";

vi.mock("../terminal/mount", () => ({
  keyboardHelp: "Tab", mountTerminal: () => ({ dispose: vi.fn(), follow: vi.fn() }),
}));
vi.mock("./worker", () => ({ createWorkerTransport: () => transport }));
const transport = new FakeTransport();
const empty = { data: new Uint8Array(), truncated: false };
const snapshot: ConnectSnapshot = {
  type: "connect_snapshot", sessionId: "test", epoch: 7, sequence: 42, board: "pico2",
  firmware: "demo.elf", loaded: true, resetAvailable: true, sysClkHz: 150000000,
  tick: 1234, running: true, halted: false, haltReason: undefined, ledOn: false,
  targetSpeed: 2, speed: 1.5, rtt: true,
  config: { mmio: "lenient", bootRom: null, components: [] }, live: { mode: "direct", mmio: "lenient" },
  componentStatus: [], supported: true,
  inputs: { gpioDriveLo: 1, gpioDriveHi: 0, buttons: [], adcChannels: 0, uartPorts: 2, ethernet: false, reset: false },
  driven: { 0: "high" }, analog: { 1: 800 }, ethernet: false, frame: null,
  terminals: { uart: [{ data: new TextEncoder().encode("ready"), truncated: true }, empty], rtt: empty, defmt: empty },
};

it("joins the running board without replaying local settings or loading firmware", () => {
  render(<App />);
  act(() => transport.emit(snapshot));
  expect(screen.getByLabelText(/Board: .*Pico 2/)).toBeInTheDocument();
  expect(screen.getByText("demo.elf")).toBeInTheDocument();
  expect(screen.getByLabelText("UART0 output")).toHaveValue("...(truncated)\nready");
  expect(screen.getAllByLabelText(/driven high/i).length).toBeGreaterThan(0);
  expect(screen.getByRole("button", { name: "Pause" })).toBeEnabled();
  expect(transport.send.mock.calls.flat().map(c => c.type)).not.toContain("init");
});

it("continues the terminal tail and ignores older generations and duplicate snapshots", () => {
  const fake = new FakeTransport();
  const factory = () => fake;
  const { result } = renderHook(() => useEmulatorWorker("pico", undefined, false, factory));
  act(() => {
    fake.emit(snapshot);
    fake.emit({ type: "uart", epoch: 7, port: 0, data: new Uint8Array([33]) });
    fake.emit(snapshot);
    fake.emit({ ...snapshot, epoch: 6, sequence: 43, tick: 0 });
  });
  expect(result.current.terminals.uart[0].text()).toBe("ready!");
  expect(result.current.recording.analog[1]).toBe(800);
  expect(result.current.tick).toBe(1234);
  expect(result.current.liveBoot.mmio).toBe("lenient");
  expect(result.current.targetSpeed).toBe(2);
  expect(fake.send).not.toHaveBeenCalled();
});

it("joins a replacement session whose generations start again", () => {
  const fake = new FakeTransport();
  const factory = () => fake;
  const { result } = renderHook(() => useEmulatorWorker("pico", undefined, false, factory));
  act(() => {
    fake.emit(snapshot);
    fake.emit({ ...snapshot, sessionId: "next", epoch: 1, sequence: 0, tick: 5 });
    fake.emit({ type: "uart", epoch: 1, port: 0, data: new Uint8Array([33]) });
  });
  expect(result.current.tick).toBe(5);
  expect(result.current.terminals.uart[0].text()).toBe("ready!");
});

it("explains observer controls and enables them on transfer except denied capabilities", () => {
  render(<App />);
  act(() => {
    transport.emit(snapshot);
    transport.update({ ...transport.status, role: "observe" });
  });
  for (const control of [
    screen.getByRole("button", { name: "Pause" }),
    screen.getByRole("button", { name: "Reset" }),
    screen.getByRole("button", { name: "Step" }),
    screen.getByLabelText("Send line"), screen.getByLabelText("Send to UART0"),
  ]) {
    expect(control).toBeDisabled();
    expect(control).toHaveAccessibleDescription(/observe/i);
  }
  expect(screen.getAllByLabelText(/driven high/i)[0]).toHaveAccessibleDescription(/observe/i);
  act(() => transport.update({ ...transport.status, role: "control",
    capabilities: { ...transport.status.capabilities, input: false, firmware: false, speed: false, wiring: false } }));
  expect(screen.getByRole("button", { name: "Pause" })).toBeEnabled();
  expect(screen.getByLabelText("Send line")).toBeDisabled();
  expect(screen.getByLabelText("Firmware")).toBeDisabled();
  expect(screen.getByText("Add component").closest("button")).toBeDisabled();
  expect(screen.getAllByLabelText("Speed")[0]).toBeDisabled();
});

it("blocks denied commands before changing optimistic state", () => {
  const fake = new FakeTransport();
  const factory = () => fake;
  const { result } = renderHook(() => useEmulatorWorker("pico", undefined, false, factory));
  act(() => {
    fake.emit({ ...snapshot, running: false });
    fake.update({ ...fake.status, role: "observe" });
  });
  act(() => {
    result.current.run();
    result.current.reset();
    result.current.sendBoardInput({ kind: "gpio", pin: 0, level: "low" });
    result.current.pushUartRx(0, "x");
    result.current.setTargetSpeed(1);
    result.current.loadElf(new Uint8Array());
    result.current.runScenario("", { seed: "0" });
  });
  expect(fake.send).not.toHaveBeenCalled();
  expect(result.current.pendingDrives.size).toBe(0);
  expect(result.current.targetSpeed).toBe(2);
  expect(result.current.uiState).toBe("paused");
});

it("rejects a pending save on disconnect before reconnect", async () => {
  const fake = new FakeTransport();
  const factory = () => fake;
  const {result} = renderHook(() => useEmulatorWorker("pico", undefined, false, factory));
  act(() => fake.emit({...snapshot,running:false}));
  const saved = result.current.saveState(false);
  act(() => fake.update({...fake.status,connection:{state:"connecting"}}));
  await expect(saved).rejects.toThrow(/disconnect/i);
});

it("retains the server project's arrangement on join", () => {
  const fake = new FakeTransport();
  const factory = () => fake;
  const {result} = renderHook(() => useEmulatorWorker("pico2", undefined, false, factory));
  const project = {name:"switch", at:{board:{x:42,y:5}}};
  act(() => fake.emit({...snapshot, project}));
  expect(result.current.remoteProject).toEqual(project);
});

it("keeps the USB terminal on a native resync and sends lines only in control", async () => {
  transport.status = { ...transport.status, role:"observe", capabilities:{...transport.status.capabilities, input:true} };
  transport.send.mockClear();
  render(<App />);
  const joined: ConnectSnapshot = { ...snapshot, inputs:{...snapshot.inputs, usb:true},
    usb:{ cable:true, status:"ready" }, terminals:{...snapshot.terminals, usb:snapshot.terminals.uart[0]} };
  act(() => transport.emit(joined));
  expect(screen.getByLabelText("USB output")).toHaveValue("...(truncated)\nready");
  expect(screen.getByLabelText("Disconnect USB")).toHaveAttribute("aria-disabled", "true");
  expect(transport.send).not.toHaveBeenCalledWith({type:"usb_dtr", high:true});
  act(() => transport.update({...transport.status, role:"control"}));
  expect(transport.send).toHaveBeenCalledWith({type:"usb_dtr", high:true});
  fireEvent.click(screen.getByLabelText("Send line"));
  const field = screen.getByLabelText("Send to USB");
  fireEvent.change(field, {target:{value:"test"}});
  fireEvent.keyDown(field, {key:"Enter"});
  expect(transport.send).toHaveBeenCalledWith({type:"usb_serial",data:new TextEncoder().encode("test\n")});
  fireEvent.click(screen.getByRole("button", {name:"UART1"}));
  await act(async () => transport.emit({...joined,sequence:43}));
  expect(screen.getByRole("button", {name:"UART1"})).toHaveAttribute("aria-pressed","true");
});
