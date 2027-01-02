import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FakeTransport } from "./session/fake";
import App from "./App";
import { Unsaved } from "./workbench/ProjectPicker";

const workers: FakeTransport[] = [];
vi.mock("./session/worker", async () => ({
  readProjectFile: async (source: string) => (await import("../bindings/pkg-node/mimop_wasm")).parse_project(source),
  createWorkerTransport: () => {
    const worker = new FakeTransport();
    workers.push(worker);
    return worker;
  },
}));
vi.mock("./terminal/mount", () => ({
  keyboardHelp:"Tab", mountTerminal:()=>({dispose:vi.fn(),follow:vi.fn()}),
}));
const inputs = {gpioDriveLo:0,gpioDriveHi:0,buttons:[],adcChannels:0,uartPorts:1,ethernet:false,reset:false};
function wiring(worker:FakeTransport, components:string[]) {
  act(()=>worker.emit({type:"boot_config",epoch:components.length ? 1 : 0,config:{mmio:"strict",bootRom:null,components},live:{mode:"direct",mmio:"strict"}}));
}
function initialize(worker:FakeTransport) {
  act(()=>worker.emit({type:"init_done",epoch:0,sysClkHz:125000000,inputs}));
  wiring(worker,[]);
}
afterEach(()=>{
  workers.length = 0;
  vi.unstubAllGlobals();
  history.replaceState(null,"","/");
  localStorage.clear();
});

it("keeps the old board through rejection and retry until the new wiring is ready",async()=>{
  history.replaceState(null,"","/?project=press&board=blue-pill");
  const item = {id:"press",file:"press.elf",license:"MIT",sha256:"1".repeat(64),size:1,source:[],projects:["../../examples/press/mimop.toml"]};
  vi.stubGlobal("fetch",vi.fn(async()=>({ok:true,json:async()=>({version:1,samples:[item]}),arrayBuffer:async()=>Uint8Array.of(1).buffer})));
  render(<App/>);
  initialize(workers[0]);
  await waitFor(()=>expect(workers.length).toBe(2));
  initialize(workers[1]);
  act(()=>workers[1].emit({type:"project_failed",epoch:0,message:"bad ELF"}));
  expect(await screen.findByRole("alert")).toHaveTextContent("bad ELF");
  expect(workers[0].close).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button",{name:"Try again"}));
  await waitFor(()=>expect(workers.length).toBe(3));
  const next = workers[2];
  initialize(next);
  act(()=>next.emit({type:"project_prepared",epoch:0}));
  act(()=>next.emit({type:"project_loaded",epoch:1}));
  act(()=>next.emit({type:"load_done",epoch:1,rtt:false}));
  expect(document.querySelector("#board-select")).toHaveAttribute("data-board","blue-pill");
  await act(async()=>{wiring(next,["button,pin=GP2,name=Press"]);});
  expect(document.querySelector("#board-select")).toHaveAttribute("data-board","pico");
  expect(document.querySelector("#project-select")).toHaveAccessibleName("Project: Press a button on GP2");
  expect(location.search).toBe("?project=press");
  expect(workers[0].close).toHaveBeenCalledOnce();
});

it("keeps the dialog after a failed save and continues only on save or discard",async()=>{
  const finish = vi.fn();
  const save = vi.fn().mockRejectedValueOnce(Error("invalid seed")).mockResolvedValueOnce(false).mockResolvedValue(true);
  if (!HTMLDialogElement.prototype.showModal)
    HTMLDialogElement.prototype.showModal = function(){this.open=true;};
  render(<Unsaved save={save} finish={finish}/>);
  const dialog = within(screen.getByRole("dialog"));
  const click = (name:string)=>fireEvent.click(dialog.getByRole("button",{name}));
  click("Save…");
  expect(await dialog.findByRole("alert")).toHaveTextContent("invalid seed");
  expect(finish).not.toHaveBeenCalled();
  click("Cancel");
  expect(finish).toHaveBeenLastCalledWith(false);
  click("Discard");
  expect(finish).toHaveBeenLastCalledWith(true);
  click("Save…");
  await waitFor(()=>expect(dialog.getByRole("button",{name:"Save…"})).toBeEnabled());
  expect(finish).toHaveBeenCalledTimes(2);
  click("Save…");
  await waitFor(()=>expect(finish.mock.calls).toEqual([[false],[true],[true]]));
});

it("does not start a linked project in an observing session",async()=>{
  history.replaceState(null,"","/?project=press");
  render(<App/>);
  const worker = workers[0];
  act(()=>worker.update({...worker.status, role:"observe"}));
  initialize(worker);
  expect(document.querySelector("#project-select")).toBeDisabled();
  expect(workers).toHaveLength(1);
});

it("shows an unknown project as a dismissible error",async()=>{
  history.replaceState(null,"","/?project=missing");
  render(<App/>);
  initialize(workers[0]);
  expect(await screen.findByRole("alert")).toHaveTextContent('Unknown project "missing"');
  fireEvent.click(screen.getByRole("button",{name:"Dismiss sample error"}));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("a share overrides both project and board query parameters",async()=>{
  history.replaceState(null,"","/?project=press&board=blue-pill#v=1&board=pico2");
  render(<App/>);
  await waitFor(()=>expect(workers).toHaveLength(1));
  initialize(workers[0]);
  await screen.findByText(/Opened from a shared link/);
  expect(document.querySelector("#board-select")).toHaveAttribute("data-board","pico2");
  expect(location.search).toBe("?board=pico2");
  expect(workers).toHaveLength(1);
});
