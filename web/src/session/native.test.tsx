import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import App from "../App";
import { workerAccess } from "./transport";

vi.mock("../terminal/mount", () => ({
  keyboardHelp: "Tab", mountTerminal: () => ({ dispose: vi.fn(), follow: vi.fn() }),
}));
vi.mock("./websocket", async importOriginal => ({
  ...await importOriginal<typeof import("./websocket")>(), nativeToken:"session",
}));

const sockets: Socket[] = [];
class Socket {
  constructor() { sockets.push(this); }
  sent: string[] = [];
  last?: { type: string; id?: number };
  send(s:string) { const command = JSON.parse(s); this.sent.push(command.type); this.last = command; }
  close() {}
  onopen = () => {};
  onmessage: (event: {data:string}) => void = () => {};
  snapshot(board:string, epoch:number, sequence:number, role="observe") {
    const state = {
      type:"connect_snapshot", sessionId:"test", role, epoch, sequence, board,
      inventory:board==="panel"?{pins:[{name:"PA1",gpio:1,port:"PA",aliases:[],kind:"gpio"}],leds:1,ports:[0,7],profile:"nucleo-f411re"}:undefined,
      capabilities:{...workerAccess.capabilities, scenarios:false},
      loaded:false, firmware:null, resetAvailable:false, running:false, tick:0,
      halted:false, sysClkHz:125000000, targetSpeed:"unlimited", truncated:[],
      inputs:{buttons:[],gpioDriveLo:0,gpioDriveHi:0,adcChannels:0,uartPorts:0,reset:false,ethernet:false},
      componentStatus:[],supported:false,driven:{},analog:{},ethernet:false,
      config:{components:[],mmio:"strict",bootRom:null}, live:{mode:"direct",mmio:"strict"},
    };
    this.onmessage({data:JSON.stringify(state)});
  }
}
afterEach(() => { vi.unstubAllGlobals(); });

const board = (name: RegExp) => screen.getByLabelText(name);
const pico = /Board: .*Pico/, bluePill = /Board: .*Blue Pill/;

it("changes the board of the only emulator, for this client and for others", async () => {
  localStorage.clear();
  vi.stubGlobal("WebSocket", Socket);
  const user = userEvent.setup();
  render(<App />);
  const socket = sockets[0];
  act(() => { socket.onopen(); socket.snapshot("pico", 1, 1); });
  expect(screen.queryByText(/Recorded inputs/)).not.toBeInTheDocument();
  let before = board(pico);
  act(() => socket.snapshot("blue-pill", 2, 1));
  expect(before).not.toBeInTheDocument();
  expect(board(bluePill)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Take control" })).toBeEnabled();
  expect(socket.sent).not.toContain("init");

  act(() => socket.snapshot("blue-pill", 2, 2, "control"));
  before = board(bluePill);
  const choose = async () => {
    await user.click(board(bluePill));
    await user.click(screen.getByRole("option", { name: "Raspberry Pi Pico" }));
  };
  await choose();
  expect(socket.last).toMatchObject({ type: "init", board: "pico" });
  act(() => socket.onmessage({ data: JSON.stringify({ type: "reject", id: socket.last!.id, message: "observe only" }) }));
  expect(await screen.findByText(/Could not load project: observe only/)).toBeInTheDocument();
  expect(before).toBeInTheDocument();

  await choose();
  act(() => socket.snapshot("pico", 3, 1, "control"));
  await waitFor(() => expect(before).not.toBeInTheDocument());
  expect(board(pico)).toBeInTheDocument();
  expect(sockets).toHaveLength(1);
  act(()=>{socket.snapshot("panel",4,1,"control");});
  expect(await screen.findByLabelText(/Board: panel/)).toBeInTheDocument();
  expect(screen.getAllByText("PA1")[0]).toBeInTheDocument();
  expect(screen.getByText("UART7")).toBeInTheDocument();
});
