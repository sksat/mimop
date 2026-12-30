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

export function connect(token: string, open = () => new WebSocket(`ws://${location.host}/ws`)): Transport {
  let status: SessionStatus = {
    connection: { state: "connecting" }, role: "observe",
    capabilities: { input: true, speed: true, firmware: false, wiring: false, boot: false, scenarios: false, saveState: false },
  };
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
  let session: string | undefined;
  let snapshots = 0;
  const warn = (message: string) => emit({ type: "warning", epoch: generation, message: "board_input: " + message });
  let decoder = new TextDecoder();
  function start() {
    const ws = socket = open();
    ws.binaryType = "arraybuffer";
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
      socket = undefined;
      notify({ state: "connecting" }, "observe");
      retry = setTimeout(start, 500);
    };
    ws.onmessage = ({ data }) => {
      if (socket !== ws || status.connection.state === "closed") return;
      // A JSON state commits all preceding binary parts of the same cut.
      if (data instanceof ArrayBuffer) {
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
      if (v.type === "reject") return warn(v.message);
      if (v.type === "ack") {
        const r = v.result;
        if (r && r.accepted < r.total) warn(`UART accepted ${r.accepted} of ${r.total} bytes at tick ${r.tick}. Remaining bytes ${r.queued ? "queued" : "dropped"}.`);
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
      session = v.sessionId;
      generation = epoch;
      sequence = v.sequence;
      if (status.connection.state !== "open" || status.role !== v.role) notify({ state: "open" }, v.role);
      const frame = display && parts.has(10) ? { ...display, buffer: parts.get(10) } : null;
      if (snapshot) {
        decoder = new TextDecoder();
        const tail = (i: number) => ({ data: new Uint8Array(parts.get(i) ?? new ArrayBuffer(0)), truncated: !!v.truncated[i] });
        // Sequence numbers on the wire restart on reconnect. The hook
        // compares snapshots across connections of the same session.
        emit({ ...v, sequence: ++snapshots, frame, terminals: {
          uart: Array.from({ length: 8 }, (_, i) => tail(i)), rtt: tail(8), defmt: tail(9),
        }} as ConnectSnapshot);
      } else {
        for (const [port, buffer] of parts) {
          if (port < 8) emit({ type: "uart", epoch, port, data: new Uint8Array(buffer) });
          if (port === 8) emit({ type: "rtt", epoch, format: "raw", data: new Uint8Array(buffer) });
          if (port === 9) emit({ type: "rtt", epoch, format: "defmt", data: decoder.decode(buffer, { stream: true }) });
        }
        if (frame) emit({ type: "frame", epoch, ...frame });
        emit({ ...v, type: "host_drives" });
        emit(v);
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
    takeControl() { if (status.connection.state === "open") socket?.send(JSON.stringify({ type: "take_control" })); },
    send(command) {
      if (!socket || status.role !== "control" || status.connection.state !== "open") return;
      if (!["run","pause","step","reset","board_input","push_uart_rx","set_speed"].includes(command.type)) return;
      if (command.type === "push_uart_rx" && command.data.length > 4096) return warn("UART input exceeds 4096 bytes, accepted 0 bytes");
      if (socket.bufferedAmount > 65536) return warn("Connection busy, command rejected");
      socket.send(JSON.stringify(command.type === "push_uart_rx" ? { ...command, data: Array.from(command.data) } : command));
    },
    close() {
      clearTimeout(retry);
      const old = socket;
      socket = undefined;
      old?.close();
      events.clear();
      changes.clear();
    },
  };
}
