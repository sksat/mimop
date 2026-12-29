import { useMemo, type ReactNode } from "react";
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
  children: ReactNode;
};

export function TerminalPanel({
  board, scenarioBusy, pushUartRx, children,
  terminals, rttAvailable,
}: TerminalPanelProps) {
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
    <div className="uart-container">
      <h2 className="output-heading">Output</h2>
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
        <p className="rtt-capability">
          RTT: not used by this firmware (no _SEGGER_RTT symbol)
        </p>
      )}
      {children}
    </div>
  );
}
