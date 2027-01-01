import { usbInputs } from "../recording/usb";
import type { ConnectSnapshot, SessionEvent, SessionStatus, Transport } from "./transport";

function readToken() {
  if (typeof location === "undefined") return null;
  const key = "mimop.native";
  const token = location.hash.startsWith("#token=") ? location.hash.slice(7) : null;
  if (token) history.replaceState(history.state, "", location.pathname + location.search);
  try {
    if (token) sessionStorage.setItem(key, token);
    return token ?? sessionStorage.getItem(key);
  } catch { return token; }
}
export const nativeToken = readToken();

/** Until the server has told what this client may do. */
export const unconnected: SessionStatus = {
  connection: { state: "connecting" }, role: "observe",
  capabilities: { input: false, speed: false, firmware: false, wiring: false, boot: false, scenarios: false, saveState: false },
};

export function connect(token: string, open = () => new WebSocket(`ws://${location.host}/ws`)): Transport {
  let status = unconnected;
  const events = new Set<(event: SessionEvent) => void>();
  const changes = new Set<(next: SessionStatus) => void>();
  function notify(connection: SessionStatus["connection"], role = status.role) {
    status = { ...status, connection, role };
    for (const change of changes) change(status);
  }
  function emit(event: SessionEvent) {
    for (const listener of events) listener(event);
  }
  let socket: WebSocket | undefined;
  let retry: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  let serial = 0;
  const uploads = new Map<number, () => void>();
  const pending = new Map<number, Parameters<Transport["send"]>[0]>();
  const received = new Set<number>();
  function busy(value: boolean) {
    if (status.busy === value) return;
    status = { ...status, busy:value };
    notify(status.connection);
  }
  function complete(id: number) {
    if (received.delete(id)) busy(received.size !== 0);
  }
  function fail(id: number, message: string) {
    const command = pending.get(id);
    pending.delete(id);
    uploads.delete(id);
    const epoch = generation;
    switch (command?.type) {
      case "scenario_run":
      case "scenario_stop": return emit({type:"scenario_error",epoch,message});
      case "save_state": return emit({ type:"state_error", requestId:command.requestId, epoch, message });
      case "restore_state": return emit({ type:"state_error", epoch, message });
      case "prepare_project":
      case "load_project": return emit({ type:"project_failed", epoch, message });
      case "board_input":
      case "usb_peer":
      case "usb_serial":
      case "usb_cable":
      case "usb_dtr":
      case "push_uart_rx": return warn(message);
      default: if (command) emit({ type:"error", epoch, message });
    }
  }
  /** USB input, one command at a time: serve refuses more while its USB host is still sending. */
  let usbQueue: Uint8Array[] = [];
  let usbSent: number | undefined;
  let usbRetry: ReturnType<typeof setTimeout> | undefined;
  function clearUsb() {
    clearTimeout(usbRetry);
    usbQueue = [];
    usbRetry = usbSent = undefined;
  }
  function sendUsb() {
    if (usbSent !== undefined || usbRetry !== undefined || !usbQueue.length || !socket) return;
    if (status.role !== "control" || status.connection.state !== "open") return clearUsb();
    const id = usbSent = ++serial;
    const data = usbQueue[0];
    pending.set(id, { type:"usb_serial", data });
    socket.send(JSON.stringify({ type:"usb_serial", data:Array.from(data), epoch:generation, id }));
  }
  /**
   * Whether the answer was for USB input and needs no further handling.
   * `taken` is what the USB host accepted when nobody else keeps the rest.
   */
  function usbAnswered(id: number, refused?: string, taken?: number) {
    if (id !== usbSent) return false;
    usbSent = undefined;
    const rest = taken === undefined ? undefined : usbQueue[0]?.subarray(taken);
    if (rest?.length) usbQueue[0] = rest;
    if (refused?.startsWith("USB busy") || rest?.length) {
      pending.delete(id);
      usbRetry = setTimeout(() => { usbRetry = undefined; sendUsb(); }, 20);
      return true;
    }
    if (refused) clearUsb();
    else {
      usbQueue.shift();
      sendUsb();
    }
    return false;
  }
  let session: string | undefined;
  let snapshots = 0;
  const warn = (message: string) => emit({ type: "warning", epoch: generation, message: "board_input: " + message });
  let decoder = new TextDecoder();
  function start() {
    const ws = socket = open();
    ws.binaryType = "arraybuffer";
    let download: { id:number; bytes:Uint8Array; offset:number; tick:number } | undefined;
    let sequence = 0;
    let waiting = true;
    const parts = new Map<number, ArrayBuffer>();
    let batch = "";
    function resync() {
      parts.clear();
      batch = "";
      if (!waiting) ws.send(JSON.stringify({ type: "resync" }));
      waiting = true;
    }
    ws.onopen = () => {
      if (socket === ws) ws.send(JSON.stringify({ type: "hello", token }));
    };
    ws.onclose = () => {
      if (socket !== ws || status.connection.state === "closed") return;
      received.clear();
      clearUsb();
      status = { ...status, busy:false };
      pending.clear();
      uploads.clear();
      socket = undefined;
      notify({ state: "connecting" }, "observe");
      retry = setTimeout(start, 500);
    };
    ws.onmessage = ({ data }) => {
      if (socket !== ws || status.connection.state === "closed") return;
      // A JSON state commits all preceding binary parts of the same cut.
      if (data instanceof ArrayBuffer) {
        if (download) {
          if (download.offset + data.byteLength > download.bytes.length) return ws.close();
          download.bytes.set(new Uint8Array(data), download.offset);
          download.offset += data.byteLength;
          return;
        }
        if (data.byteLength < 13) return resync();
        const h = new DataView(data);
        const key = h.getUint32(1, true) + "/" + h.getUint32(5, true);
        if (h.getUint32(9, true) !== data.byteLength - 13 || (batch && batch !== key)) return resync();
        batch = key;
        parts.set(h.getUint8(0), data.slice(13));
        return;
      }
      const v = JSON.parse(data);
      if (v.type === "denied") {
        notify({ state: "closed", reason: "Session token denied" });
        ws.close();
        return;
      }
      if (v.type === "upload_ready") {
        uploads.get(v.id)?.();
        uploads.delete(v.id);
        return;
      }
      if (v.type === "received") {
        if (pending.has(v.id)) {
          received.add(v.id);
          busy(true);
        }
        return;
      }
      if (v.type === "progress") {
        if (v.epoch === generation && !waiting) emit({...v,type:"state"});
        return;
      }
      if (["end","ack","reject"].includes(v.type)) complete(v.id);
      if (v.type === "reject") return usbAnswered(v.id, v.message) ? undefined : fail(v.id, v.message);
      if (v.type === "begin") {
        if (download || v.kind !== "state" || !Number.isSafeInteger(v.length) || v.length < 1 || v.length > 9 * 1048576) return ws.close();
        download = {id:v.id, bytes:new Uint8Array(v.length), offset:0, tick:v.tick};
        return;
      }
      if (v.type === "end") {
        const command = pending.get(v.id);
        if (!download || download.id !== v.id || download.offset !== download.bytes.length || command?.type !== "save_state") return ws.close();
        pending.delete(v.id);
        emit({type:"state_saved", epoch:generation, requestId:command.requestId, bytes:download.bytes, tick:download.tick});
        download = undefined;
        return;
      }
      if (v.type === "ack") {
        const r = v.result;
        if (pending.get(v.id)?.type === "take_spi_result") emit({ type: "spi_result", epoch: generation, result: r });
        if (pending.get(v.id)?.type === "take_i2c_result") emit({ type: "i2c_result", epoch: generation, result: r });
        const usb = pending.get(v.id)?.type.startsWith("usb_");
        // serve also sends the applied USB inputs in usbRecording.
        if (pending.delete(v.id) && r?.event && !usb) emit({ epoch:generation, ...r.event });
        if (usbAnswered(v.id, undefined, r?.queued ? undefined : r?.accepted)) return;
        if (r && r.accepted < r.total && !(usb && r.queued)) warn(`${usb ? "USB" : "UART"} accepted ${r.accepted} of ${r.total} bytes at tick ${r.tick}. Remaining bytes ${r.queued ? "queued" : "dropped"}.`);
        return;
      }
      const { epoch, display } = v;
      const snapshot = v.type === "connect_snapshot";
      const same = v.sessionId === session;
      if (same && (epoch < generation || (epoch === generation && v.sequence <= sequence))) {
        parts.clear();
        batch = "";
        return;
      }
      if ((batch && batch !== epoch + "/" + v.sequence) ||
          (!snapshot && (waiting || !same || epoch !== generation || v.sequence !== sequence + 1))) return resync();
      waiting = false;
      batch = "";
      if (epoch !== generation) clearUsb();
      session = v.sessionId;
      generation = epoch;
      sequence = v.sequence;
      const advertised = snapshot && v.capabilities;
      if (advertised) status = { ...status, capabilities:advertised };
      if (advertised || status.connection.state !== "open" || status.role !== v.role) notify({ state: "open" }, v.role);
      const frame = display && parts.has(10) ? { ...display, buffer: parts.get(10) } : null;
      if (snapshot) {
        decoder = new TextDecoder();
        const tail = (i: number) => ({ data: new Uint8Array(parts.get(i) ?? new ArrayBuffer(0)), truncated: !!v.truncated[i] });
        // Sequence numbers on the wire restart on reconnect. The hook
        // compares snapshots across connections of the same session.
        emit({ ...v, sequence: ++snapshots, frame, terminals: {
          uart: Array.from({ length: 8 }, (_, i) => tail(i)), rtt: tail(8), defmt: tail(9), usb: tail(11),
        }} as ConnectSnapshot);
      } else {
        for (const [port, buffer] of parts) {
          if (port < 8) emit({ type: "uart", epoch, port, data: new Uint8Array(buffer) });
          if (port === 11) emit({ type: "usb_tx", epoch, data: new Uint8Array(buffer) });
          if (port === 8) emit({ type: "rtt", epoch, format: "raw", data: new Uint8Array(buffer) });
          if (port === 9) emit({ type: "rtt", epoch, format: "defmt", data: decoder.decode(buffer, { stream: true }) });
        }
        if (frame) emit({ type: "frame", epoch, ...frame });
        if (v.componentStatus) emit({ ...v, type:"bus_components" });
        emit({ ...v, type: "host_drives" });
        emit(v);
      }
      if (v.scenario?.type === "scenario_started") {
        emit({ type:"scenario_started",epoch });
      } else if (["scenario_done","scenario_error","scenario_stopped"].includes(v.scenario?.type)) emit({...v.scenario,epoch});
      if (v.usbRecording) {
        for (const entry of usbInputs(v.usbRecording)) emit({ type:"input_applied", epoch, entry });
      }
      parts.clear();
      if (v.end) notify({ state: "closed", reason: v.end });
    };
  }
  start();
  return {
    get status() { return status; },
    subscribe(event, change) {
      events.add(event);
      changes.add(change);
      return () => { events.delete(event); changes.delete(change); };
    },
    resync() { socket?.send(JSON.stringify({type:"resync"})); },
    takeControl() { if (status.connection.state === "open") socket?.send(JSON.stringify({ type: "take_control", epoch:generation, id:++serial })); },
    send(command) {
      if (!socket || status.role !== "control" || status.connection.state !== "open") return;
      if (command.type.includes("debug_snapshot") || (command.type.startsWith("scenario_") && !status.capabilities.scenarios)) return;
      if (command.type === "usb_serial") {
        for (let i = 0; i < command.data.length; i += 4000) usbQueue.push(command.data.slice(i, i + 4000));
        return sendUsb();
      }
      if (command.type === "usb_cable") clearUsb();
      const id = ++serial;
      const epoch = generation;
      pending.set(id, command);
      if (socket.bufferedAmount > 65536) return fail(id, "Connection busy, command rejected");
      const send = (value: object) => {
        const text = JSON.stringify({ ...value, epoch, id });
        if (new TextEncoder().encode(text).length > 16384) {
          fail(id, "Command exceeds 16 KiB");
          return false;
        }
        socket!.send(text);
        return true;
      };
      if (command.type === "push_uart_rx") {
        if (command.data.length > 4096) return fail(id, "UART input exceeds 4096 bytes, accepted 0 bytes");
        send({ ...command, data:Array.from(command.data) });
      } else if ("data" in command) {
        const { data, type:kind } = command;
        const peer = command.type === "load_project" ? command.peer : undefined;
        const attachment = command.type === "restore_state" ? command.firmware : peer && { name:peer.spec, bytes:peer.bytes };
        const name = "name" in command ? command.name : attachment?.name;
        const length = data.length + (attachment?.bytes.length ?? 0);
        if (!send({type:"begin", kind, name:name?.split(/[\\/]/).pop() || kind, length, stateLength:data.length, usbPeer:peer?.spec,
          forRestore:command.type === "set_boot_rom" && command.forRestore})) return;
        const ws = socket;
        uploads.set(id, () => {
          for (const bytes of [data, attachment?.bytes]) {
            if (bytes) for (let i=0; i<bytes.length; i+=16384) ws.send(bytes.slice(i,i+16384));
          }
          send({type:"end"});
        });
      } else send(command);
    },
    close() {
      clearTimeout(retry);
      clearUsb();
      const old = socket;
      socket = undefined;
      old?.close();
      events.clear();
      changes.clear();
    },
  };
}

// Keep the authenticated connection and its role across a keyed workbench remount.
let shared: Transport | undefined;
let retiring: ReturnType<typeof setTimeout> | undefined;
export function workbenchConnection(token: string): Transport {
  clearTimeout(retiring);
  if (shared?.status.connection.state === "open") shared.resync?.();
  const session = shared ??= connect(token);
  return {
    ...session,
    get status() { return session.status; },
    close() {
      retiring = setTimeout(() => {
        session.close();
        shared = undefined;
      }, 0);
    },
  };
}
