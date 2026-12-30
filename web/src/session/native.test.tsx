import { act, render, screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";
import App from "../App";
import { workerAccess } from "./transport";

vi.mock("../terminal/mount", () => ({
  keyboardHelp: "Tab", mountTerminal: () => ({ dispose: vi.fn(), follow: vi.fn() }),
}));
vi.mock("./websocket", async importOriginal => ({
  ...await importOriginal<typeof import("./websocket")>(), nativeToken:"session",
}));

it("remounts for a remote board on the same authenticated socket", () => {
  const sockets: Socket[] = [];
  class Socket {
    constructor() { sockets.push(this); }
    sent: string[] = [];
    send(s:string) { this.sent.push(JSON.parse(s).type); }
    close() {}
    onopen = () => {};
    onmessage: (event: {data:string}) => void = () => {};
    snapshot(board:string, epoch:number, sequence:number) {
      const state = {
        type:"connect_snapshot", sessionId:"test", role:"observe", epoch, sequence, board,
        capabilities:{...workerAccess.capabilities, scenarios:false},
        loaded:false, firmware:null, resetAvailable:false, running:false, tick:0,
        halted:false, sysClkHz:125000000, targetSpeed:"unlimited", truncated:[],
        inputs:{buttons:[],gpioDriveLo:0,gpioDriveHi:0,adcChannels:0,uartPorts:0,reset:false,ethernet:false},
        devices:[],supported:false,driven:{},analog:{},ethernet:false,
        config:{components:[],mmio:"strict",bootRom:null}, live:{mode:"direct",mmio:"strict"},
      };
      this.onmessage({data:JSON.stringify(state)});
    }
  }
  vi.stubGlobal("WebSocket",Socket);
  try {
    localStorage.clear();
    render(<App />);
    const socket=sockets[0];
    act(() => { socket.onopen(); socket.snapshot("pico",1,1); });
    const before = screen.getByLabelText(/Board: .*Pico/);
    act(() => socket.snapshot("blue-pill",2,1));
    expect(before).not.toBeInTheDocument();
    expect(socket.sent).toContain("resync");
    act(() => socket.snapshot("blue-pill",2,2));
    expect(screen.getByLabelText(/Board: .*Blue Pill/i)).toBeInTheDocument();
    expect(screen.getByRole("button",{name:"Take control"})).toBeEnabled();
    expect(sockets).toHaveLength(1);
    expect(socket.sent).not.toContain("init");
  } finally {
    vi.unstubAllGlobals();
  }
});
