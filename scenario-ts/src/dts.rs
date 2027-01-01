//! Stable TypeScript declarations for board-specific scenario APIs.
use mimop::board::Board;
use mimop::board_io::{BoardInput, BoardSignals};
use mimop::fault::{FaultCapabilities, UartLineError};

#[derive(Clone, Debug)]
pub struct BoardTypeInfo {
    pub name: String,
    pub pins: Vec<(String, u8)>,
    pub gpio_count: u8,
    pub adc_channels: Vec<u8>,
    pub uart_ports: Vec<u8>,
    pub buttons: Vec<String>,
    pub ethernet: bool,
    pub can: u8,
    pub fault: FaultCapabilities,
}

impl BoardTypeInfo {
    pub fn from_board<B: Board + BoardInput + BoardSignals + ?Sized>(
        name: &str,
        board: &B,
    ) -> Self {
        let caps = board.input_capabilities();
        let gpio_count = board.gpio_upper_state().map_or_else(
            || board.gpio_output_state().pin_count,
            |upper| 64 + upper.pin_count,
        );
        let pins = mimop::scenario::runner::pin_aliases(name, board);
        Self {
            name: name.into(),
            pins,
            gpio_count,
            adc_channels: (0..32)
                .filter(|n| caps.adc_channels & (1 << n) != 0)
                .map(|n| n as u8)
                .collect(),
            uart_ports: (0..8)
                .filter(|n| caps.paced_uart_ports & (1 << n) != 0)
                .map(|n| n as u8)
                .collect(),
            buttons: caps
                .buttons
                .into_iter()
                .filter(|s| !s.eq_ignore_ascii_case("bootsel"))
                .collect(),
            ethernet: caps.ethernet,
            can: caps.can,
            fault: board.fault_capabilities(),
        }
    }
}

fn union(items: impl IntoIterator<Item = String>) -> String {
    let mut items: Vec<_> = items.into_iter().collect();
    items.sort();
    items.dedup();
    if items.is_empty() {
        "never".into()
    } else {
        items
            .chunks(8)
            .map(|chunk| chunk.join(" | "))
            .collect::<Vec<_>>()
            .join(" |\n      ")
    }
}

fn numeric_union(items: impl IntoIterator<Item = u8>) -> String {
    let mut items: Vec<_> = items.into_iter().collect();
    items.sort_unstable();
    items.dedup();
    if items.is_empty() {
        "never".into()
    } else {
        items
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

fn pin_union(pins: &[(String, u8)], gpio_count: u8) -> String {
    let mut aliases: Vec<_> = pins
        .iter()
        .filter(|(_, pin)| *pin < gpio_count)
        .map(|(alias, _)| alias.as_str())
        .collect();
    let families = [
        "GP", "gpio", "D", "A", "PA", "PB", "PC", "PD", "PE", "PF", "PG", "PH",
    ];
    aliases.sort_by_key(|alias| {
        let family = families
            .iter()
            .position(|prefix| alias.starts_with(prefix))
            .unwrap_or(families.len());
        let suffix = families
            .get(family)
            .and_then(|prefix| alias.strip_prefix(prefix))
            .unwrap_or("");
        (family, suffix.parse::<u8>().unwrap_or(u8::MAX))
    });
    aliases.dedup();
    let result = aliases
        .chunks(8)
        .map(|chunk| {
            chunk
                .iter()
                .map(|alias| format!("{alias:?}"))
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect::<Vec<_>>()
        .join(" |\n      ");
    if result.is_empty() {
        "never".into()
    } else {
        result
    }
}

pub fn generate(boards: &[BoardTypeInfo]) -> String {
    let mut boards = boards.to_vec();
    boards.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = String::from("declare module \"mimop-scenario\" {\n");
    out.push_str(r#"  /**
   * On boards supporting pin-routed components, the CLI attaches `export const components: ComponentSpec[]` after firmware load.
   * Use model[@0xNN],key=PIN,... with optional spi=N or i2c=N.
   * SPI (spi-loopback, spi-echo, spi-regs, w25q16) uses sck, mosi and/or miso, optional cs.
   * I2C uses scl and sda. The address is required for i2c-regs and defaults to 0x50
   * for 24c01, 24c02, 24c32, 24c64, 24c128, 24c256 and 24c512.
   */
  export type ComponentSpec = string;
"#);
    out.push_str(
        "  export type Duration = `${number}${\"s\"|\"ms\"|\"us\"|\"ns\"|\"ps\"|\"fs\"}`;\n",
    );
    out.push_str(&format!(
        "  export type BoardName = {};\n",
        union(boards.iter().map(|b| format!("{:?}", b.name)))
    ));
    for (map, values) in [
        (
            "PinMap",
            boards
                .iter()
                .map(|b| (b.name.as_str(), pin_union(&b.pins, b.gpio_count)))
                .collect::<Vec<_>>(),
        ),
        (
            "AdcMap",
            boards
                .iter()
                .map(|b| {
                    (
                        b.name.as_str(),
                        numeric_union(b.adc_channels.iter().copied()),
                    )
                })
                .collect(),
        ),
        (
            "UartMap",
            boards
                .iter()
                .map(|b| (b.name.as_str(), numeric_union(b.uart_ports.iter().copied())))
                .collect(),
        ),
        (
            "ButtonMap",
            boards
                .iter()
                .map(|b| {
                    (
                        b.name.as_str(),
                        union(
                            b.buttons
                                .iter()
                                .filter(|s| !s.eq_ignore_ascii_case("bootsel"))
                                .map(|s| format!("{s:?}")),
                        ),
                    )
                })
                .collect(),
        ),
        (
            "CanMap",
            boards
                .iter()
                .map(|b| (b.name.as_str(), union((0..b.can).map(|n| n.to_string()))))
                .collect(),
        ),
        (
            "EthernetMap",
            boards
                .iter()
                .map(|b| {
                    (
                        b.name.as_str(),
                        if b.ethernet { "Ethernet" } else { "NoEthernet" }.into(),
                    )
                })
                .collect(),
        ),
    ] {
        out.push_str(&format!("  export interface {map} {{\n"));
        for (name, value) in values {
            out.push_str(&format!("    {name:?}: {value};\n"));
        }
        out.push_str("  }\n");
    }
    out.push_str("  export interface FaultMap {\n");
    for board in &boards {
        out.push_str(&format!("    {:?}: {{\n", board.name));
        if !board.fault.sram.is_empty() {
            out.push_str("      /** Flips SRAM bits at the next input boundary, once. */\n");
            out.push_str("      sramXor(addr: number, xor: number): void;\n");
        }
        if !board.fault.registers.is_empty() {
            let cores = numeric_union(board.fault.registers.iter().map(|(core, _)| *core));
            let regs = union(
                board
                    .fault
                    .registers
                    .iter()
                    .flat_map(|(_, names)| names.iter().map(|name| format!("{name:?}"))),
            );
            out.push_str("      /** Flips architectural register bits at the next input boundary, once. */\n");
            out.push_str(&format!(
                "      regXor(core: {cores}, reg: {regs}, xor: number): void;\n"
            ));
        }
        if !board.fault.flash.is_empty() {
            out.push_str("      /** Flips one persistent flash array byte at the next input boundary, once. */\n");
            out.push_str("      flashXor(addr: number, xor: number): void;\n");
        }
        if board.fault.watchdog_reset {
            out.push_str(
                "      /** Triggers a watchdog-cause reset at the next input boundary, once. */\n",
            );
            out.push_str("      watchdogReset(): void;\n");
        }
        if !board.fault.uart_rx_errors.is_empty() {
            let ports = numeric_union(board.fault.uart_rx_errors.iter().map(|(port, _)| *port));
            let has_break = board
                .fault
                .uart_rx_errors
                .iter()
                .any(|(_, errors)| errors.contains(&UartLineError::Break));
            let errors = union(board.fault.uart_rx_errors.iter().flat_map(|(_, errors)| {
                errors
                    .iter()
                    .map(|e| {
                        format!(
                            "{:?}",
                            match e {
                                UartLineError::Framing => "framing",
                                UartLineError::Parity => "parity",
                                UartLineError::Break => "break",
                                UartLineError::Noise => "noise",
                            }
                        )
                    })
                    .filter(|e| e != "\"break\"")
            }));
            if has_break {
                out.push_str("      /** Injects a one-shot break frame with no payload at the next input boundary. */\n");
                out.push_str(&format!(
                    "      uartRxError(port: {ports}, error: \"break\"): void;\n"
                ));
            }
            out.push_str("      /** Injects one-shot UART RX frames at the next input boundary; framing, parity, and noise set their respective receive error flags. */\n");
            out.push_str(&format!("      uartRxError(port: {ports}, data: string | Uint8Array | number[], error: {errors}): void;\n"));
        }
        if board.fault.dma_channels > 0 {
            let channels = numeric_union(0..board.fault.dma_channels);
            out.push_str("      /** Halts a BUSY DMA channel at the next input boundary, once; an idle channel fails the run with InputRejected at apply time. */\n");
            out.push_str(&format!(
                "      dmaBusError(channel: {channels}, access: \"read\" | \"write\"): void;\n"
            ));
        }
        out.push_str("    };\n");
    }
    out.push_str("  }\n");
    out.push_str(r#"  export type PinOf<B extends BoardName> = PinMap[B];
  export type AdcOf<B extends BoardName> = AdcMap[B];
  export type UartOf<B extends BoardName> = UartMap[B];
  export type ButtonOf<B extends BoardName> = ButtonMap[B];
  /** Boards without an Ethernet port. `never` would be accepted wherever `Ethernet` is. */
  export interface NoEthernet { readonly __noEthernet: unique symbol }
  export type CanOf<B extends BoardName> = CanMap[B];
  export interface CanFrame {
    /** 11 bits, or 29 bits if extended. */
    id: number; extended?: boolean; data?: Bytes;
    /** A remote frame has no data and asks for dlc bytes. */
    remote?: boolean; dlc?: number;
    /** A CAN FD frame has up to 64 bytes: 0 to 8, 12, 16, 20, 24, 32, 48 or 64. */
    fd?: boolean;
    /** Sends the data of a CAN FD frame at the data bit rate of the firmware. */
    brs?: boolean;
    /** Marks the sender of a CAN FD frame as error passive. */
    esi?: boolean;
  }
  export interface CanEvent extends ScenarioEvent { readonly kind: "can"; readonly controller: number; readonly id: number; readonly extended: boolean; readonly remote: boolean; readonly fd: boolean; readonly brs: boolean; readonly esi: boolean; readonly dlc: number; readonly data: Uint8Array }
  /** The other node on the cable of a CAN controller. */
  export interface Can {
    /** Starts off. Without a node that acknowledges, the firmware gets an error and retries. */
    acknowledge(on?: boolean): void;
    /** Needs a firmware that has set up its bit timing and pins. */
    send(frame: CanFrame): void;
    /** Matches only acknowledged firmware frames that finish after registration. */
    frame(match?: { id?: number; extended?: boolean; remote?: boolean; fd?: boolean; brs?: boolean; data?: Bytes }): Cond<CanEvent>;
  }
  export type EthernetOf<B extends BoardName> = EthernetMap[B];
  export type Bytes = Uint8Array | number[];
  export interface FrameMatch {
    /** Colon-separated hex octets, e.g. 02:00:00:00:00:01. */
    dst?: string; src?: string;
    /** EtherType at byte 12. */
    type?: number;
    /**
     * Checks EtherType 0x0800, byte 14 = 0x45 (20-byte IPv4 header), protocol 17
     * and any specified ports at offsets 34 and 36. Fragment flags and offset
     * are ignored, so first fragments match and later fragments can match by chance.
     */
    udp?: { srcPort?: number; dstPort?: number };
    bytes?: { at: number; data: Bytes }[];
  }
  export interface FrameEvent extends ScenarioEvent { readonly kind: "frame"; readonly data: Uint8Array }
  /** The cable starts unplugged unless the CLI received --ethernet. */
  export interface Ethernet {
    /**
     * Idempotent. The PHY needs 100 ms of virtual time after plugging in.
     * Firmware takes longer to notice. Earlier frames are lost with only a warning.
     */
    plug(): void;
    unplug(): void;
    /**
     * Sending while unplugged fails the run. Supply 14..1518 bytes without FCS.
     * Short frames are padded to 60 bytes on the wire. Keep the scenario running
     * until the firmware reacts. Frames still in flight when the scenario ends
     * never reach the firmware and produce no warning.
     */
    send(frame: Bytes): void;
    /** Matches only firmware frames that finish after registration. */
    frame(match?: FrameMatch): Cond<FrameEvent>;
  }
  export interface Endpoint { mac: string; ip: string; port: number }
  export interface Net {
    /** Broadcast requests default to a zero target MAC. Replies require target.mac. */
    arp(p: { op: "request" | "reply"; sender: { mac: string; ip: string }; target: { mac?: string; ip: string } }): Uint8Array;
    udp(p: { src: Endpoint; dst: Endpoint; payload: string | Bytes }): Uint8Array;
    /** Checks lengths and, unless verify is false, IPv4 and nonzero UDP checksums. Fragments omit udp. */
    parse(frame: Bytes, options?: { verify?: boolean }): ParsedFrame;
    /** Decodes UTF-8. Throws on invalid input. */
    text(bytes: Bytes): string;
  }
  export interface ParsedFrame {
    dst: string; src: string; type: number; payload: Uint8Array;
    arp?: { op: number; sender: { mac: string; ip: string }; target: { mac: string; ip: string } };
    ipv4?: { src: string; dst: string; protocol: number; ttl: number; payload: Uint8Array };
    udp?: { srcPort: number; dstPort: number; payload: Uint8Array };
  }
  export interface ScenarioEvent { readonly tick: bigint; readonly at: string; readonly kind: string; readonly pin?: number; readonly level?: boolean; readonly port?: number; readonly line?: string }
  export interface Cond<E extends ScenarioEvent = ScenarioEvent> { readonly __condition: "condition"; readonly __event?: E }
  export interface State { readonly __state: "state" }
  /** Counts later matching events; expect throws CountMismatch if the value differs. */
  export interface Counter { readonly value: number; expect(n: number): void }
  export interface MonitorHandle { stop(): void }
  export interface Rng { nextU64(): bigint; int(lo: number, hi: number): number; float(): number; bool(p?: number): boolean; pick<T>(items: readonly T[]): T }
  export interface ScenarioError extends Error { readonly kind: string; readonly detail: unknown }
  export interface Gpio {
    /** Matches only edges observed after registration. */
    rise(): Cond; fall(): Cond; edge(): Cond;
    /** True immediately if the current boundary sample already matches. */
    level(high: boolean): Cond; high(): Cond; low(): Cond;
    isHigh(): State; isLow(): State;
    /** Input is applied before the next instruction. */
    set(high: boolean): void; release(): void;
  }
  export interface Uart {
    /** Exact string match, or a Rust-regex RegExp (no lookaround/backrefs; flags i, m, s, u). */
    line(pattern: string | RegExp): Cond;
    /** Applied before the next instruction. Success means accepted for pacing; baud persists per port. */
    send(data: string | Uint8Array | number[], options?: { baud?: number }): void;
  }
  /** Input is applied before the next instruction. */
  export interface Button { press(): void; release(): void }
  /** Input is applied before the next instruction. */
  export interface Adc { setVolts(volts: number): void; setMillivolts(mv: number): void }
  export interface Scenario<B extends BoardName> {
    /** Counts from 0: CAN1 is 0. */
    can(controller: CanOf<B>): Can;
    ethernet: EthernetOf<B>;
    net: Net;
    fault: FaultMap[B];
    /** Drives RUN/RESET before the next instruction on boards with a reset contract. */
    reset(): void;
    usb(action: {cable: boolean} | {event: "suspend" | "resume" | "reset" | "crc" | "bit_stuff" | "timeout" | "sequence"} | {expect: number[]} | {transfer:
      {control: {setup: number[], data: number[]}} |
      {in: {endpoint: number, size: number, length: number}} |
      {out: {endpoint: number, size: number, data: number[]}} |
      {iso: {endpoint: number, data: number[]}} |
      {sector: {input: number, output: number, lba: number, write?: number[]}}
    }): void;
    spi(transfer: {bus: number, words: number[], hz: number}): void;
    i2c(transfer: {bus: number, address: number, write?: number[], read?: number, restart?: boolean, hz: number}): void;
    gpio(pin: PinOf<B> | number): Gpio;
    uart(port: UartOf<B>): Uart;
    setTemperature(celsius: number): void;
    adc(channel: AdcOf<B>): Adc;
    button(name: ButtonOf<B>): Button;
    /** Deadline is inclusive; from anchors it to an event tick, otherwise now. */
    wait<E extends ScenarioEvent>(condition: Cond<E>, options?: { within?: Duration; from?: ScenarioEvent }): Promise<E>;
    /** Resumes at the first boundary at or after the duration. */
    sleep(duration: Duration): Promise<void>;
    ms(n: number): Duration;
    us(n: number): Duration;
    ns(n: number): Duration;
    sec(n: number): Duration;
    count(condition: Cond): Counter;
    monitor: {
      /** Checks now and at every later boundary. */
      always(state: State, description?: string): MonitorHandle;
      /** Rejects matching events observed after registration. */
      never(event: Cond, description?: string): MonitorHandle;
      /** Each trigger creates a deadline-bound obligation; pending obligations are inconclusive at run end. */
      implies(trigger: Cond, response: Cond, within: Duration, description?: string): MonitorHandle;
    };
    all(...states: State[]): State;
    any(...states: State[]): State;
    not(state: State): State;
    /** Independent named stream; each name may be requested once. */
    rng(name: string): Rng;
    /** The run waits for every spawned task. */
    spawn(task: () => Promise<unknown>): void;
    log(...args: unknown[]): void;
    now(): { tick: bigint; at: string };
  }
}
"#);
    out
}
