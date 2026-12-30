import { act, fireEvent, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import { TerminalSession } from "../terminal/session";
import { TerminalPanel } from "./TerminalPanel";

const dispose = vi.fn();
vi.mock("../terminal/mount", () => ({
  keyboardHelp: "Tab",
  mountTerminal: vi.fn(() => ({ dispose, follow: vi.fn(), selection: () => "selected" })),
}));

it("mounts one empty screen and marks unread traffic even after an epoch change", () => {
  const terminals = new TerminalSession();
  const props = { terminals, board: "pico", scenarioBusy: false, mobileOpen: undefined,
    pushUartRx: vi.fn(), rttAvailable: null } as const;
  const { container, rerender, unmount } = render(<TerminalPanel {...props} />);
  expect(container.querySelectorAll(".terminal-screen")).toHaveLength(1);
  const other = screen.getByRole("button", { name: "UART1" });
  act(() => {
    terminals.reset(1);
    terminals.uart[1].append("new");
  });
  expect(other).toHaveAttribute("data-unread", "true");
  expect(dispose).toHaveBeenCalledTimes(1);
  fireEvent.click(other);
  expect(dispose).toHaveBeenCalledTimes(2);
  expect(other).toHaveAttribute("data-unread", "false");
  fireEvent.click(screen.getByRole("button", { name: "Send line" }));
  const input = screen.getByLabelText("Send to UART1");
  fireEvent.change(input, { target: { value: "draft" } });
  const toggle = screen.getByRole("button", { name: "Terminal" });
  fireEvent.click(toggle);
  fireEvent.click(toggle);
  expect(input).toHaveValue("draft");
  rerender(<TerminalPanel {...props} scenarioBusy />);
  expect(input).toBeDisabled();
  expect(screen.getByText("Scenario")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Terminal actions" }));
  dispose.mockClear();
  fireEvent.click(screen.getByText("Clear"));
  expect(dispose).toHaveBeenCalledTimes(1);
  expect(terminals.uart[1].position).toBe(0);
  expect(terminals.uart[1].snapshot().epoch).toBe(1);
  unmount();
  expect(dispose).toHaveBeenCalled();
});

it("keeps the bounded log across phone tabs and copies only the selection", async () => {
  const terminals = new TerminalSession();
  const props = { terminals, board: "arduino-uno", scenarioBusy: false,
    pushUartRx: vi.fn(), rttAvailable: false } as const;
  const { rerender } = render(<TerminalPanel {...props} mobileOpen={false} />);
  const output = terminals.uart[0];
  act(() => output.append("x".repeat(output.limit + 1)));
  const log = screen.getByLabelText<HTMLTextAreaElement>("UART0 output");
  expect(log.readOnly).toBe(true);
  await vi.waitFor(() => expect(log.value).toBe("...(truncated)\n" + "x".repeat(output.limit)));
  rerender(<TerminalPanel {...props} mobileOpen />);
  const writeText = vi.fn().mockResolvedValue(undefined);
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  try {
    fireEvent.click(screen.getByRole("button", { name: "Terminal actions" }));
    fireEvent.click(screen.getByText("Copy"));
    expect(writeText).toHaveBeenCalledWith("selected");
  } finally {
    vi.unstubAllGlobals();
  }
});

it("marks the first decoded line unread and keeps defmt read-only", () => {
  const terminals = new TerminalSession();
  render(<TerminalPanel terminals={terminals} board="pico" scenarioBusy={false}
    pushUartRx={vi.fn()} rttAvailable />);
  act(() => terminals.defmt.append("formatted\n"));
  const channel = screen.getByRole("button", { name: "defmt" });
  expect(channel).toHaveAttribute("data-unread", "true");
  fireEvent.click(channel);
  expect(channel).toHaveAttribute("data-unread", "false");
  expect(screen.queryByRole("button", { name: "Hex" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Send line" })).toBeNull();
  expect(screen.getByLabelText("defmt output")).toHaveValue("formatted\n");
});

it("keeps xterm mounted and copies the entire dump beyond the rendered window", () => {
  const terminals = new TerminalSession();
  terminals.uart[0].append("AB" + "x".repeat(99998));
  const writeText = vi.fn();
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  try {
    render(<TerminalPanel terminals={terminals} board="pico" scenarioBusy={false}
      pushUartRx={vi.fn()} rttAvailable={false} />);
    dispose.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Hex" }));
    const output = screen.getByRole("region", { name: "UART0 hex output" });
    expect(output.textContent!.length).toBeLessThan(5000);
    expect(output).toHaveTextContent("00018698");
    fireEvent.click(screen.getByRole("button", { name: "Terminal actions" }));
    fireEvent.click(screen.getByText("Copy"));
    expect(writeText).toHaveBeenCalledWith(expect.stringMatching(/^00000000 {2}41 42/));
    const range = document.createRange();
    range.selectNodeContents(output.firstElementChild!.firstElementChild!.firstElementChild!);
    window.getSelection()!.addRange(range);
    fireEvent.click(screen.getByRole("button", { name: "Terminal actions" }));
    fireEvent.click(screen.getByText("Copy"));
    expect(writeText).toHaveBeenLastCalledWith("00018698  ");
    window.getSelection()!.removeAllRanges();
    fireEvent.click(screen.getByRole("button", { name: "Text" }));
    expect(dispose).not.toHaveBeenCalled();
  } finally {
    vi.unstubAllGlobals();
    localStorage.removeItem("mimop:terminal-mode");
  }
});

it.each(["nrf52840-dk", "xiao-nrf52840"] as const)("opens RTT then follows defmt without UART on %s", board => {
  const terminals = new TerminalSession();
  render(<TerminalPanel {...{ board, terminals, scenarioBusy: false, pushUartRx: vi.fn(), rttAvailable: null }} />);
  expect(screen.queryByText(/UART/)).toBeNull();
  expect(screen.getByLabelText("RTT output")).toBeDefined();
  act(() => terminals.defmt.append("led on!"));
  expect(screen.getByLabelText("defmt output")).toBeDefined();
});

it("selects USB once and keeps DTR independent of tab visibility", () => {
  const sendUsb = vi.fn();
  const terminals = new TerminalSession();
  const props = { terminals, board:"pico", scenarioBusy:false, pushUartRx:vi.fn(), sendUsb, rttAvailable:false } as const;
  const ready = <TerminalPanel {...props} usb={{cable:true,status:"ready"}} />;
  const detached = <TerminalPanel {...props} usb={{cable:false,status:"detached"}} />;
  const { rerender } = render(detached);
  const tab = screen.getByRole("button", { name:"USB" });
  rerender(ready);
  expect(tab).toHaveAttribute("aria-pressed", "true");
  expect(sendUsb).toHaveBeenCalledWith({type:"usb_dtr",high:true});
  fireEvent.click(screen.getByRole("button", {name:"UART1"}));
  act(() => terminals.usb.append("hello"));
  expect(tab).toHaveAttribute("data-unread", "true");
  expect(sendUsb).toHaveBeenCalledTimes(1);
  rerender(detached);
  expect(sendUsb).toHaveBeenLastCalledWith({type:"usb_dtr",high:false});
  fireEvent.click(tab);
  fireEvent.click(screen.getByRole("button", { name:"Connect USB" }));
  expect(sendUsb).toHaveBeenLastCalledWith({type:"usb_cable",plugged:true});
  fireEvent.click(screen.getByRole("button", {name:"UART0"}));
  rerender(ready);
  expect(tab).toHaveAttribute("aria-pressed", "false");
});

it("leaves a UART draft selected and explains USB setup to observers", () => {
  const props = { terminals:new TerminalSession(), board:"pico", scenarioBusy:false,
    pushUartRx:vi.fn(), sendUsb:vi.fn(), rttAvailable:false } as const;
  const { rerender } = render(<TerminalPanel {...props} usb={{cable:true,status:"enumerating"}} />);
  fireEvent.click(screen.getByRole("button", {name:"Send line"}));
  fireEvent.change(screen.getByLabelText("Send to UART0"), {target:{value:"draft"}});
  rerender(<TerminalPanel {...props} usb={{cable:true,status:"ready"}} inputReason="Observe only" />);
  expect(screen.getByRole("button", { name:"UART0" })).toHaveAttribute("aria-pressed","true");
  fireEvent.click(screen.getByRole("button", {name:"USB"}));
  expect(screen.getByLabelText("Send to USB")).toBeDisabled();
  rerender(<TerminalPanel {...props} usb={{cable:true,status:"no_serial"}} inputReason="Observe only" />);
  expect(screen.getByText("The USB device has no serial port")).toBeVisible();
  expect(props.sendUsb).not.toHaveBeenCalled();
});

it("shows setup failures, sends exact hex bytes and clears only USB", ({ onTestFinished }) => {
  vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
  onTestFinished(() => { vi.unstubAllGlobals(); });
  const terminals = new TerminalSession();
  const sendUsb = vi.fn();
  const props = { terminals, board:"pico", scenarioBusy:false, sendUsb, pushUartRx:vi.fn(), rttAvailable:false } as const;
  const {rerender} = render(<TerminalPanel {...props} usb={{cable:true,status:"enumerating"}} />);
  fireEvent.click(screen.getByRole("button", {name:"USB"}));
  expect(screen.getByText(/Waiting for the firmware/)).toBeVisible();
  for (const status of ["stalled", "malformed"] as const) {
    rerender(<TerminalPanel {...props} usb={{cable:true,status}} />);
    expect(screen.getByRole("status")).toHaveTextContent(/stalled|Invalid USB/);
  }
  rerender(<TerminalPanel {...props} usb={{cable:true,status:"ready"}} />);
  fireEvent.click(screen.getByRole("button", {name:"Hex"}));
  fireEvent.click(screen.getByRole("button", {name:"Send line"}));
  const field = screen.getByLabelText("Send to USB");
  fireEvent.change(field, {target:{value:"00 ff"}});
  fireEvent.keyDown(field, {key:"Enter"});
  expect(sendUsb).toHaveBeenLastCalledWith({type:"usb_serial",data:new Uint8Array([0,255])});
  act(() => { terminals.usb.append("usb"); terminals.uart[0].append("uart"); });
  fireEvent.click(screen.getByRole("button", {name:"Terminal actions"}));
  fireEvent.click(screen.getByText("Clear"));
  expect(terminals.usb.text()).toBe("");
  expect(terminals.uart[0].text()).toBe("uart");
  localStorage.removeItem("mimop:terminal-mode");
});
