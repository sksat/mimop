import {expect,it,vi} from "vitest";
import {connect} from "./websocket";
class Socket {
  sent:string[]=[];
  send(s:string){this.sent.push(s)}
  close(){}
  onopen=()=>{};
  onclose=()=>{};
  onmessage: (event: { data: string | ArrayBuffer }) => void = () => {};
  emit(data:object){this.onmessage({data:data instanceof ArrayBuffer?data:JSON.stringify(data)})}
}
it("authenticates, resynchronizes gaps and reconnects without old events",()=>{
  vi.useFakeTimers();
  const sockets:Socket[]=[];
  const t=connect("secret",()=>{const s=new Socket();sockets.push(s);return s as unknown as WebSocket});
  const events=vi.fn();
  t.subscribe(events,vi.fn());
  const s=sockets[0];
  s.onopen();
  expect(JSON.parse(s.sent[0])).toEqual({type:"hello",token:"secret"});
  const snap={type:"connect_snapshot",epoch:2,sequence:1,role:"observe",truncated:[]};
  s.emit(snap);
  expect(t.status.role).toBe("observe");
  s.emit({type:"state",sequence:2,epoch:1});
  expect(events).toHaveBeenCalledTimes(1);
  s.emit({type:"state",sequence:3,epoch:2});
  expect(JSON.parse(s.sent.at(-1)!)).toEqual({type:"resync"});
  s.emit({...snap,sequence:4,role:"control"});
  expect(t.status.role).toBe("control");
  s.onclose();
  vi.advanceTimersByTime(1000);
  expect(sockets.length).toBe(2);
  s.emit({...snap,sequence:5});
  expect(events).toHaveBeenCalledTimes(2);
  sockets[1].emit({...snap,sequence:6,end:"timeout"});
  expect(t.status.connection).toEqual({state:"closed",reason:"timeout"});
  t.close();
  vi.useRealTimers();
});
it("does not retry a denied token",()=>{
  const s=new Socket();
  const t=connect("wrong",()=>s as unknown as WebSocket);
  s.emit({type:"denied"});
  expect(t.status.connection.state).toBe("closed");
  t.close();
});
it("commits terminal data with its state and skips duplicate batches",()=>{
  const s=new Socket();
  const t=connect("secret",()=>s as unknown as WebSocket);
  const events=vi.fn();
  t.subscribe(events,vi.fn());
  const data=new Uint8Array([0,1,0,0,0,1,0,0,0,1,0,0,0,65]);
  s.emit(data.buffer);
  expect(events).not.toHaveBeenCalled();
  s.emit({type:"connect_snapshot",epoch:1,sequence:1,role:"control",truncated:[true]});
  expect(events.mock.calls[0][0].terminals.uart[0]).toEqual({data:new Uint8Array([65]),truncated:true});
  data[5]=2;
  for(let i=0;i<2;i++){
    s.emit(data.buffer);
    s.emit({type:"state",epoch:1,sequence:2,role:"control"});
  }
  expect(events.mock.calls.filter(([e])=>e.type==="uart")).toHaveLength(1);
  t.close();
});

it("uses a new generation even when its sequence restarts", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events, vi.fn());
  const snapshot = { type: "connect_snapshot", sessionId: "abc", role: "control", truncated: [] };
  s.emit({ ...snapshot, epoch: 1, sequence: 10 });
  s.emit({ ...snapshot, epoch: 2, sequence: 1 });
  expect(events.mock.lastCall?.[0].epoch).toBe(2);
  t.send({ type: "push_uart_rx", port: 0, data: new Uint8Array([65, 66]) });
  expect(JSON.parse(s.sent.at(-1)!)).toMatchObject({ epoch: 2, type: "push_uart_rx", port: 0, data: [65, 66] });
  s.emit({ type: "ack", result: { accepted: 1, total: 2, tick: 10, queued: true } });
  expect(events.mock.lastCall?.[0].message).toContain("1 of 2");
  t.close();
});

it("uses advertised access, frames uploads and correlates replies", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events, vi.fn());
  s.emit({ type:"connect_snapshot", epoch:7, sequence:1, role:"control", truncated:[], capabilities:{ firmware:true, saveState:true } });
  expect(t.status.capabilities.firmware).toBe(true);
  t.send({type:"load_elf", name:"demo", data:new Uint8Array(17000)});
  const begin = JSON.parse(s.sent[0]);
  expect(begin).toMatchObject({type:"begin",epoch:7,kind:"load_elf",length:17000});
  s.emit({type:"upload_ready",id:begin.id});
  expect(s.sent[1]).toHaveLength(16384);
  expect(JSON.parse(s.sent[3])).toMatchObject({type:"end",id:begin.id,epoch:7});
  s.emit({type:"reject",id:begin.id,message:"bad image"});
  expect(events.mock.lastCall?.[0]).toMatchObject({type:"error", message:"bad image"});
  t.send({type:"save_state",requestId:4,compressed:true});
  const {id} = JSON.parse(s.sent.at(-1)!);
  s.emit({type:"begin",id,kind:"state",length:2,tick:45});
  s.emit(new Uint8Array([1,2]).buffer);
  s.emit({type:"end",id});
  expect(events.mock.lastCall?.[0]).toMatchObject({type:"state_saved",requestId:4,tick:45,bytes:new Uint8Array([1,2])});
  t.close();
});

it("does not send upload bytes until accepted", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  s.emit({type:"connect_snapshot",epoch:1,sequence:1,role:"control",truncated:[]});
  t.send({type:"restore_state",data:new Uint8Array(2)});
  expect(s.sent).toHaveLength(1);
  t.close();
});

it("settles a rejected state request once", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events,vi.fn());
  s.emit({type:"connect_snapshot",epoch:1,sequence:1,role:"control",truncated:[]});
  t.send({type:"save_state",requestId:13,compressed:false});
  const {id}=JSON.parse(s.sent[0]);
  for (let i=0;i<2;i++) s.emit({type:"reject",id,message:"stale generation"});
  expect(events.mock.calls.filter(([e])=>e.type==="state_error")).toHaveLength(1);
  expect(events.mock.lastCall?.[0].requestId).toBe(13);
  t.close();
});

it("keeps the workbench busy until completion", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  s.emit({type:"connect_snapshot",epoch:1,sequence:1,role:"control",truncated:[]});
  t.send({type:"save_state",requestId:7,compressed:true});
  const {id}=JSON.parse(s.sent[0]);
  s.emit({type:"received",id});
  expect(t.status.busy).toBe(true);
  s.emit({type:"reject",id,message:"pause first"});
  expect(t.status.busy).toBe(false);
  t.close();
});

it("restores USB tail, follows stream 11 and restricts input to the controller", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events, vi.fn());
  const data = new Uint8Array([11,1,0,0,0,1,0,0,0,1,0,0,0,65]);
  s.emit(data.buffer);
  const usb = { cable:true, status:"ready" };
  s.emit({ type:"connect_snapshot", epoch:1, sequence:1, role:"observe", truncated:[], usb });
  expect(events.mock.calls[0][0].terminals.usb.data).toEqual(new Uint8Array([65]));
  t.send({ type:"usb_dtr", high:true });
  expect(s.sent).toHaveLength(0);
  data[5] = 2;
  s.emit(data.buffer);
  s.emit({ type:"state", epoch:1, sequence:2, role:"control", usb });
  expect(events).toHaveBeenCalledWith({ type:"usb_tx", epoch:1, data:new Uint8Array([65]) });
  t.send({ type:"usb_serial", data:new Uint8Array([0,255]) });
  expect(JSON.parse(s.sent[0])).toMatchObject({ type:"usb_serial", data:[0,255] });
  t.close();
});

it("records USB input once when serve acknowledges and publishes the same write", () => {
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events, vi.fn());
  s.emit({ type:"connect_snapshot", epoch:1, sequence:1, role:"control", truncated:[] });
  t.send({ type:"usb_serial", data:new Uint8Array([65]) });
  const entry = {tick:5, action:{kind:"usb_serial", bytes:[65]}};
  s.emit({type:"ack", id:JSON.parse(s.sent[0]).id, result:{event:{type:"input_applied",entry}}});
  s.emit({type:"state", epoch:1, sequence:2, role:"control", usbRecording:'{"tick":5,"usb":"serial","bytes":[65]}\n'});
  expect(events.mock.calls.flat().filter(e => e.type === "input_applied")).toEqual([{type:"input_applied",epoch:1,entry}]);
  t.close();
});

it("sends a large USB paste in order and repeats what serve is too busy to take", () => {
  vi.useFakeTimers();
  const s = new Socket();
  const t = connect("secret", () => s as unknown as WebSocket);
  const events = vi.fn();
  t.subscribe(events, vi.fn());
  s.emit({ type:"connect_snapshot", epoch:1, sequence:1, role:"control", truncated:[] });
  const paste = Uint8Array.from({ length:9000 }, (_, i) => i & 255);
  t.send({ type:"usb_serial", data:paste });
  const got: number[] = [];
  for (let i = 0, refused = false; i < s.sent.length; i++) {
    const { id, data } = JSON.parse(s.sent[i]);
    if (i === 1 && !refused) {
      refused = true;
      s.emit({ type:"reject", id, message:"USB busy, accepted 0 bytes" });
      vi.advanceTimersByTime(20);
      continue;
    }
    // The USB host is nearly full once, then full once.
    const accepted = i === 0 ? 100 : i === 2 ? 0 : data.length;
    got.push(...data.slice(0, accepted));
    s.emit({ type:"ack", id, result:{ accepted, total:data.length, queued:false, tick:1 } });
    vi.advanceTimersByTime(20);
  }
  expect(s.sent.length).toBe(6);
  expect(got).toEqual([...paste]);
  expect(events.mock.calls.flat().filter(e => e.type === "warning")).toEqual([]);
  t.close();
  vi.useRealTimers();
});

it("sends scenario commands only to an editable native session",()=>{
  const socket=new Socket();
  const t=connect("secret",()=>socket as unknown as WebSocket);
  const events=vi.fn();
  t.subscribe(events,vi.fn());
  socket.onopen();
  socket.emit({type:"connect_snapshot",sessionId:"panel",epoch:1,sequence:1,role:"control",truncated:[],capabilities:{scenarios:true}});
  t.send({type:"scenario_run",source:"test",seed:"1"});
  expect(JSON.parse(socket.sent.at(-1)!)).toMatchObject({type:"scenario_run",source:"test"});
  socket.emit({type:"state",sessionId:"panel",epoch:1,sequence:2,scenario:{type:"scenario_done",passed:true}});
  expect(events).toHaveBeenCalledWith({type:"scenario_done",epoch:1,passed:true});
  t.close();
});
