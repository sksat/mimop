import { isAvr, nativeBoard } from "../nativeBoard";
import { useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import type { UsbCommand, UsbState } from "../session/protocol";
import { uartPortsForBoard } from "../boards";
import { saveFile } from "../saveFile";
import { Icon } from "../components/Icon";
import { UartRxInput } from "../components/UartRxInput";
import type { useEmulatorWorker } from "../hooks/useEmulatorWorker";
import { mountHex } from "../terminal/hexView";
import { keyboardHelp, mountTerminal } from "../terminal/mount";
import type { TerminalPort } from "../terminal/session";
import type { Board } from "../wasm";
import "./terminal.css";

/** `title` names the board if there are several. */
type Props = { title?: string } & Pick<ReturnType<typeof useEmulatorWorker>, "terminals" | "rttAvailable" | "pushUartRx"> & {
  board: Board;
  usb?: UsbState;
  sendUsb?: (command: UsbCommand) => void;
  scenarioBusy: boolean;
  inputReason?: string;
  mobileOpen?: boolean;
};

interface Channel {
  label?: string;
  name: string;
  port: TerminalPort;
  peer: string;
  uart?: number;
}

function PortLabel({ channel, active, select }: {
  channel: Channel; active: boolean; select?: () => void;
}) {
  const { name, port, peer } = channel;
  const unread = useSyncExternalStore(port.observe, () => port.snapshot().hasUnread);
  const dot = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    port.follow(active);
    return port.subscribe(chunk => {
      if (!chunk) port.follow(active);
    });
  }, [active, port]);
  useLayoutEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unsubscribe = port.subscribe(chunk => {
      clearTimeout(timer);
      dot.current?.toggleAttribute("data-flow", !!chunk);
      if (chunk) timer = setTimeout(() => dot.current?.removeAttribute("data-flow"), 400);
    });
    return () => {
      clearTimeout(timer);
      unsubscribe();
    };
  }, [port]);
  const title = unread ? peer + " · New output" : peer;
  const content = <>{channel.label ?? name}<span ref={dot} aria-hidden="true" className="tx-dot" /></>;
  return select
    ? <button title={title} aria-pressed={active} data-unread={unread} onClick={select}>{content}</button>
    : <span title={title} data-unread={unread}>{content}</span>;
}

// Keep an accessible log, including output that cursor movement overwrote.
// Reading the byte ring at most ten times a second also bounds work in bursts.
function Transcript({ channel: { port, name } }: { channel: Channel }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const update = () => {
      timer = undefined;
      ref.current!.value = (port.truncated ? "...(truncated)\n" : "") + port.text();
    };
    update();
    const off = port.subscribe(chunk => {
      if (chunk) timer ??= setTimeout(update, 100);
      else {
        clearTimeout(timer);
        update();
      }
    });
    return () => { clearTimeout(timer); off(); };
  }, [port]);
  return <textarea className="visually-hidden" tabIndex={-1} readOnly ref={ref} aria-label={name + " output"} />;
}

export function TerminalPanel({ title, board, usb, sendUsb, scenarioBusy, inputReason, pushUartRx, mobileOpen, terminals, rttAvailable }: Props) {
  const [mode, setMode] = useState(() => {
    try { return localStorage.getItem("mimop:terminal-mode") === "Hex" ? "Hex" : "Text"; }
    catch { return "Text"; }
  });
  const ports = title ? `ports-${title}` : "ports";
  const hexHost = useRef<HTMLDivElement>(null);
  const hexView = useRef<ReturnType<typeof mountHex> | null>(null);
  const [open, setOpen] = useState(true);
  const [line, setLine] = useState(false);
  const [selected, setSelected] = useState("UART0");
  const [autoSelect, setAutoSelect] = useState(true);
  const ready = usb?.cable && usb.status === "ready";
  if (ready && autoSelect) {
    setAutoSelect(false);
    setSelected("USB");
  }
  useLayoutEffect(() => {
    if (!ready || inputReason || scenarioBusy || !sendUsb) return;
    // CDC PSTN §6.3.12. DTR follows the open port across tab changes.
    const epoch = terminals.usb.snapshot().epoch;
    sendUsb({ type:"usb_dtr", high:true });
    return () => {
      if (epoch === terminals.usb.snapshot().epoch) sendUsb({ type:"usb_dtr", high:false });
    };
  }, [ready, inputReason, scenarioBusy, sendUsb, terminals]);
  const [size, setSize] = useState("");
  const screen = useRef<HTMLDivElement>(null);
  const terminal = useRef<ReturnType<typeof mountTerminal> | null>(null);
  const actions = useRef<HTMLDetailsElement>(null);
  const [saveError, setSaveError] = useState("");
  const raw = useSyncExternalStore(terminals.rtt.observe, () => terminals.rtt.snapshot().hasOutput);
  const decoded = useSyncExternalStore(terminals.defmt.observe, () => terminals.defmt.snapshot().hasOutput);
  const channels: Channel[] = uartPortsForBoard(board).map(uart => ({
    label: nativeBoard(board)?.view?.uarts.find(u => u.port === uart)?.label,
    name: "UART" + uart, port: terminals.uart[uart], uart,
    peer: board.startsWith("nucleo-") ? "ST-LINK" : isAvr(board) ? "USB serial" : "Serial adapter",
  }));
  if (usb) channels.push({ name:"USB", port:terminals.usb, peer:"USB serial" });
  if (raw || ((rttAvailable || channels.length === 0) && !decoded)) channels.push({ name: "RTT", port: terminals.rtt, peer: "Debug probe" });
  if (decoded) channels.push({ name: "defmt", port: terminals.defmt, peer: "RTT · Debug probe" });
  const requested = selected === "RTT" && decoded && !raw ? "defmt" : selected;
  const { name, port, uart } = channels.find(c => c.name === requested) ?? channels[0];
  const hex = mode === "Hex" && name !== "defmt";
  const usbSelected = name === "USB";
  const setup = usbSelected && !ready;
  const visible = (mobileOpen ?? open) && !setup;
  // xterm.reset retains partial UTF-8 and escape sequences across resets.
  const revision = useSyncExternalStore(port.observe, port.revision);
  const shown = usb ? Math.max(4, uartPortsForBoard(board).length + 1) : 3;
  const extras = channels.slice(shown);
  const extraUnread = useSyncExternalStore(terminals.rtt.observe, () => terminals.rtt.snapshot().hasUnread);
  const defmtUnread = useSyncExternalStore(terminals.defmt.observe, () => terminals.defmt.snapshot().hasUnread);

  useLayoutEffect(() => {
    if (!raw && name !== "RTT") terminals.rtt.follow(false);
    if (!decoded && name !== "defmt") terminals.defmt.follow(false);
  }, [raw, decoded, terminals, name, revision]);

  useLayoutEffect(() => {
    if (!visible) return;
    const send = scenarioBusy || inputReason ? undefined
      : usbSelected ? (data: Uint8Array) => sendUsb?.({ type:"usb_serial", data })
      : uart === undefined ? undefined : (data: Uint8Array) => {
        setAutoSelect(false);
        pushUartRx(uart, data);
      };
    const instance = mountTerminal(screen.current!, port, name, send, setSize);
    terminal.current = instance;
    return () => {
      instance.dispose();
      terminal.current = null;
    };
  }, [name, port, usbSelected, sendUsb, pushUartRx, revision, inputReason, scenarioBusy, uart, visible]);

  useLayoutEffect(() => {
    if (!visible) return;
    if (!hex) {
      terminal.current?.follow();
      return;
    }
    const view = mountHex(hexHost.current!, port);
    hexView.current = view;
    return () => {
      view.dispose();
      hexView.current = null;
    };
  }, [hex, port, revision, visible]);

  function label(channel: Channel) {
    return <PortLabel key={channel.name} channel={channel}
      active={visible && channel.name === name}
      select={channels.length > 1 ? () => { setSelected(channel.name); setOpen(true); } : undefined} />;
  }

  async function copy() {
    const text = hexView.current?.copy() ?? (terminal.current?.selection() || port.text());
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      // Plain HTTP lacks the async clipboard API.
      const field = document.createElement("textarea");
      field.className = "visually-hidden";
      field.value = text;
      document.body.append(field);
      field.select();
      try { document.execCommand("copy"); } finally { field.remove(); }
    }
  }

  function save() {
    setSaveError("");
    void saveFile(`${title ?? board}-${name}${name === "defmt" ? ".txt" : ".log"}`, "Terminal output", new Blob([port.bytes()], { type: "text/plain" }))
      .catch(error => setSaveError(`Could not save the file: ${error}`));
  }
  return <section className="terminal" aria-label={title && `Terminal of ${title}`} data-open={open} data-mobile={mobileOpen}>
    <header className="terminal-header" title={keyboardHelp}>
      <strong>{title ?? "Terminal"}</strong>
      <div className="terminal-ports">
        {channels.slice(0, shown).map(label)}
      </div>
      {extras.length > 0 && <details className="terminal-actions extra-ports">
        <summary data-unread={extraUnread || defmtUnread}>
          {extras.some(c => c.name === name) ? name : "More"}<span className="tx-dot" />
        </summary>
        <div onClick={event => { event.currentTarget.closest("details")!.open = false; }}>
          {extras.map(label)}
        </div>
      </details>}
      <span className="terminal-size">{!hex && size}</span>
      {name !== "defmt" && <div className="terminal-mode" role="group" aria-label="Terminal display">
        {["Text", "Hex"].map(value => <button key={value} aria-pressed={mode === value}
          onClick={() => {
            setMode(value);
            try { localStorage.setItem("mimop:terminal-mode", value); } catch { /* Optional preference. */ }
          }}>{value}</button>)}
      </div>}
      {scenarioBusy ? <span title="Input disabled during scenario">Scenario</span> :
        (uart !== undefined || (usbSelected && ready)) && <button disabled={!!inputReason} aria-description={inputReason} aria-label="Send line" title="Send line" aria-expanded={line}
          onClick={() => { setOpen(true); setLine(!line); }}>↵</button>}
      <details ref={actions} className="terminal-actions" onMouseDown={e => { if (hex) e.preventDefault(); }} onKeyDown={e => {
        if (e.key === "Escape") {
          actions.current!.open = false;
          actions.current!.querySelector("summary")!.focus();
        }
      }}>
        <summary aria-label="Terminal actions" role="button">•••</summary>
        <div onClick={() => { actions.current!.open = false; }}>
          <button onClick={copy}>Copy</button>
          <button onClick={save}>Save…</button>
          <button onClick={() => port.reset(port.snapshot().epoch)}>Clear</button>
          {rttAvailable === false && <small>RTT: not used by this firmware (no _SEGGER_RTT symbol)</small>}
        </div>
      </details>
      <button className="terminal-toggle" aria-expanded={open} aria-controls={ports}
        aria-label="Terminal" onClick={() => setOpen(!open)}><Icon name="down" /></button>
    </header>
    {saveError && <p role="alert">{saveError}</p>}
    <div id={ports} className="uart-container">
      {channels.map(channel => <Transcript key={channel.name} channel={channel} />)}
      {uartPortsForBoard(board).map(index => <div key={index} hidden={!line || uart !== index} onChangeCapture={() => setAutoSelect(false)}>
        <UartRxInput hex={mode === "Hex"} label={"UART" + index} disabled={scenarioBusy || !!inputReason} disabledReason={inputReason}
          onSend={data => pushUartRx(index, data)} />
      </div>)}
      {usb && <div hidden={!line || !usbSelected || !ready}>
        <UartRxInput hex={hex} label="USB" disabled={!ready || scenarioBusy || !!inputReason}
          disabledReason={inputReason} onSend={data => sendUsb?.({ type:"usb_serial", data })} />
      </div>}
      {setup && usb && <div className="usb-setup" role="status">
        {!usb.cable ? <>USB is not connected. Click the USB connector on the board, or{" "}
          <button disabled={scenarioBusy || !!inputReason} aria-description={inputReason}
            onClick={() => sendUsb?.({type:"usb_cable", plugged:true})}>Connect USB</button></>
          : usb.status === "no_serial" ? "The USB device has no serial port"
          : usb.status === "malformed" ? "Invalid USB device descriptor."
          : usb.status === "stalled" ? "USB setup stalled."
          : "Waiting for the firmware to set up USB…"}
      </div>}
      <div className="terminal-screen" hidden={setup}>
        <div className="terminal-text" data-covered={hex} ref={screen} />
        {hex && <div className="terminal-hex" role="region" aria-label={name + " hex output"}
          ref={hexHost} onClick={() => {
            if (window.getSelection()?.isCollapsed) terminal.current?.focus();
          }} />}
      </div>
    </div>
  </section>;
}
