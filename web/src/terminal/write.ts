import type { Terminal } from "@xterm/xterm";
import type { TerminalPort } from "./session";

// The port ring is also the pending queue. Never enqueue another write
// until xterm has parsed the last one, even if a tab misses frames.
export function connectOutput(port: TerminalPort, terminal: Pick<Terminal, "write" | "reset">) {
  let cursor = 0;
  let frame: number | undefined;
  let busy = false;
  let reset = false;
  let disposed = false;

  function schedule() {
    if (!disposed && !busy && frame === undefined && (reset || cursor < port.position)) {
      frame = requestAnimationFrame(flush);
    }
  }
  function flush() {
    frame = undefined;
    if (reset || cursor < port.position - port.limit) {
      terminal.reset();
      cursor = Math.max(0, port.position - port.limit);
      reset = false;
    }
    if (cursor === port.position) return;
    const data = port.bytes(cursor, 8192);
    cursor += data.length;
    busy = true;
    terminal.write(data, () => {
      busy = false;
      schedule();
    });
  }
  const unsubscribe = port.subscribe(chunk => {
    if (chunk === null) reset = true;
    schedule();
  });
  schedule();
  return () => {
    disposed = true;
    unsubscribe();
    if (frame !== undefined) cancelAnimationFrame(frame);
  };
}
