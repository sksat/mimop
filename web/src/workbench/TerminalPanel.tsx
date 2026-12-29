import { useMemo, useState, useSyncExternalStore } from "react";
import { BOARD_UART_PORTS } from "../boards";
import type { Board } from "../wasm";
import { UartTerminal } from "../components/UartTerminal";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";

const UART_HEIGHT_SINGLE = 200;
const UART_HEIGHT_STACKED = 150;

type TerminalPanelProps = Pick<ReturnType<typeof useEmulatorWorker>,
  "terminals" | "rttAvailable" | "pushUartRx"
> & {
  board: Board;
  scenarioBusy: boolean;
  mobileOpen: boolean;
};

export function TerminalPanel({
  board, scenarioBusy, pushUartRx, mobileOpen,
  terminals, rttAvailable,
}: TerminalPanelProps) {
  const activity = useMemo(() => {
    const ports = [...terminals.uart, terminals.rtt, terminals.defmt];
    return {
      subscribe(notify: () => void) {
        const remove = ports.map(port => port.observe(notify));
        return () => remove.forEach(off => off());
      },
      snapshot: () => ports.some(port => port.snapshot().hasOutput),
    };
  }, [terminals]);
  const received = useSyncExternalStore(activity.subscribe, activity.snapshot);
  const [choice, setChoice] = useState<boolean>();
  const open = choice ?? received;
  const uartPorts = BOARD_UART_PORTS[board];
  const uartHeight =
    uartPorts.length > 1 ? UART_HEIGHT_STACKED : UART_HEIGHT_SINGLE;

  const sendToPort = useMemo(() => {
    const senders = new Map<number, (data: Uint8Array) => void>();
    for (const port of uartPorts) {
      senders.set(port, (data: Uint8Array) => pushUartRx(port, data));
    }
    return senders;
  }, [uartPorts, pushUartRx]);

  return (
    <section className="terminal" data-open={open} data-mobile={mobileOpen}>
      <button className="terminal-toggle" aria-expanded={open} aria-controls="ports"
        aria-label="Terminal" onClick={() => setChoice(!open)}>
        Terminal {received && <span className="received">●</span>}
        <span aria-hidden="true">{open ? "⌄" : "⌃"}</span>
      </button>
      <div id="ports" className="uart-container">
        {uartPorts.map((port) => (
          <UartTerminal
            key={port}
            label={`UART${port} Output`}
            output={terminals.uart[port]}
            height={uartHeight}
            onSend={sendToPort.get(port)}
            inputDisabled={scenarioBusy}
          />
        ))}
        <UartTerminal output={terminals.rtt} height={uartHeight} label="RTT Output" hideEmpty />
        <UartTerminal output={terminals.defmt} height={uartHeight} label="defmt Output" hideEmpty />
        {rttAvailable === false && (
          <details className="rtt-capability">
            <summary>Port info</summary>
            <p>RTT: not used by this firmware (no _SEGGER_RTT symbol)</p>
          </details>
        )}
      </div>
    </section>
  );
}
