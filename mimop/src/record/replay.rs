use crate::board::UartRxAccept;
use crate::board_io::{BoardInput, BoardSignals, InputCapabilities, InputError};
use crate::fault::Fault;
use crate::record::input::{
    Action, At, EthernetInput, InputEvent, InputScript, Level, PinRef, UsbInput,
};
use crate::record::time::{Timeline, fs_to_tick_ceil};
use std::collections::VecDeque;
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedEvent {
    pub tick: u64,
    pub seq: u64,
    pub source: usize,
    pub index: usize,
    pub action: Action,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleError(pub String);
impl std::fmt::Display for ScheduleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ScheduleError {}
pub struct InputSchedule {
    ticks: VecDeque<ResolvedEvent>,
    times: VecDeque<(u128, ResolvedEvent)>,
    next_seq: u64,
    usb_retry: Option<u64>,
    usb_waiting: VecDeque<ResolvedEvent>,
}
impl InputSchedule {
    pub fn validate(
        &self,
        caps: &InputCapabilities,
        fault_caps: &crate::fault::FaultCapabilities,
        names: &[String],
        board: &str,
        gpio_in: bool,
    ) -> Result<(), String> {
        for event in self.pending() {
            let unsupported = match &event.action {
                Action::Gpio {
                    pin: PinRef::Number(pin),
                    ..
                } => !caps.can_drive(*pin),
                Action::Gpio { .. } => true,
                Action::Button { name, .. } => !caps.buttons.contains(name),
                Action::Temperature(c) => !c.is_finite(),
                Action::Adc { channel, .. } => {
                    *channel >= 32 || caps.adc_channels & (1u32 << channel) == 0
                }
                Action::Supply { name, .. } => caps.supply(name).is_none(),
                Action::Uart { port, .. } => {
                    *port >= 8 || caps.paced_uart_ports & (1u8 << port) == 0
                }
                Action::Usb(_) if !caps.usb => return Err(format!("{board} has no USB connector")),
                Action::Usb(_) => false,
                Action::Ethernet(_) => !caps.ethernet,
                Action::Can(x) => x.validate().is_err(),
                Action::Spi(x) => x.validate().is_err(),
                Action::I2c(x) => x.validate().is_err(),
                Action::Reset => !caps.reset,
                Action::Fault(fault) => !fault_caps.supports(fault),
            };
            if unsupported {
                if event.source == 0 && gpio_in {
                    return Err(format!("--gpio-in is not supported on {board}"));
                }
                return Err(format!(
                    "{} at tick {} ({}): unsupported action {:?} on {}",
                    source_label(event.source, event.index),
                    event.tick,
                    names
                        .get(event.source)
                        .map(String::as_str)
                        .unwrap_or("scenario"),
                    event.action,
                    board
                ));
            }
        }
        Ok(())
    }
    pub fn new(
        sources: Vec<Vec<InputEvent>>,
        hz: u64,
        resolve_pin: &dyn Fn(&str) -> Option<u8>,
    ) -> Result<Self, ScheduleError> {
        let mut ticks = Vec::new();
        let mut times = Vec::new();
        let mut next_seq = 0;
        for (source, list) in sources.into_iter().enumerate() {
            for (index, event) in list.into_iter().enumerate() {
                let tick = match event.at {
                    At::Tick(n) => n,
                    At::Fs(n) => fs_to_tick_ceil(n, hz).map_err(ScheduleError)?,
                };
                let action = match event.action {
                    Action::Gpio {
                        pin: PinRef::Name(s),
                        level,
                    } => Action::Gpio {
                        pin: PinRef::Number(resolve_pin(&s).ok_or_else(|| {
                            ScheduleError(format!(
                                "source {} event {}: unknown pin {s}",
                                source + 1,
                                index + 1
                            ))
                        })?),
                        level,
                    },
                    a => a,
                };
                let resolved = ResolvedEvent {
                    tick,
                    seq: next_seq,
                    source,
                    index,
                    action,
                };
                next_seq += 1;
                match event.at {
                    At::Tick(_) => ticks.push(resolved),
                    At::Fs(fs) => times.push((fs, resolved)),
                }
            }
        }
        ticks.sort_by_key(|e| e.tick);
        times.sort_by_key(|e| e.0);
        Ok(Self {
            ticks: ticks.into(),
            times: times.into(),
            next_seq,
            usb_retry: None,
            usb_waiting: VecDeque::new(),
        })
    }
    pub(crate) fn has_times(&self) -> bool {
        !self.times.is_empty()
    }
    fn next_time(&self, timeline: Option<&Timeline>) -> Option<u64> {
        let (fs, event) = self.times.front()?;
        Some(timeline.map_or(event.tick, |t| t.due_tick(fs.saturating_mul(1000))))
    }
    pub fn next_due(&self, timeline: Option<&Timeline>) -> Option<u64> {
        self.ticks
            .front()
            .map(|e| e.tick)
            .into_iter()
            .chain(self.next_time(timeline))
            .min()
    }
    pub fn remaining(&self) -> usize {
        self.ticks.len() + self.times.len() + self.usb_waiting.len()
    }
    pub fn pending(&self) -> impl Iterator<Item = &ResolvedEvent> {
        self.ticks
            .iter()
            .chain(self.times.iter().map(|(_, e)| e))
            .chain(&self.usb_waiting)
    }
    pub fn pop_due(&mut self, now: u64, timeline: Option<&Timeline>) -> Vec<ResolvedEvent> {
        let mut due = Vec::new();
        while self.ticks.front().is_some_and(|e| e.tick <= now) {
            due.push(self.ticks.pop_front().unwrap());
        }
        while let Some(tick) = self.next_time(timeline).filter(|&tick| tick <= now) {
            let (_, mut event) = self.times.pop_front().unwrap();
            event.tick = tick;
            due.push(event);
        }
        due.sort_unstable_by_key(|e| (e.tick, e.seq));
        due
    }
    pub(crate) fn usb_pending(&self) -> bool {
        self.usb_retry.is_some()
    }
    // A later write must not overtake the suffix of a partially accepted one.
    pub(crate) fn serial_turn(&mut self, event: ResolvedEvent) -> Option<ResolvedEvent> {
        if let Some(seq) = self.usb_retry
            && seq != event.seq
        {
            self.usb_waiting.push_back(event);
            return None;
        }
        self.usb_retry = None;
        Some(event)
    }
    pub(crate) fn next_serial(&mut self) -> Option<ResolvedEvent> {
        self.usb_waiting.pop_front()
    }
    pub fn push_continuation(&mut self, mut event: ResolvedEvent) {
        event.seq = self.next_seq;
        if matches!(event.action, Action::Usb(UsbInput::Serial(_))) {
            self.usb_retry = Some(event.seq);
        }
        self.next_seq += 1;
        let offset = self.ticks.partition_point(|e| e.tick <= event.tick);
        self.ticks.insert(offset, event)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyOutcome {
    pub delivered: Vec<(u8, Option<u64>)>,
    pub continuation: Option<ResolvedEvent>,
    pub warnings: Vec<String>,
}
pub fn apply<B: BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    ev: &ResolvedEvent,
    now: u64,
) -> Result<ApplyOutcome, InputError> {
    let mut out = ApplyOutcome {
        delivered: Vec::new(),
        continuation: None,
        warnings: Vec::new(),
    };
    match &ev.action {
        Action::Gpio {
            pin: PinRef::Number(p),
            level,
        } => board.drive_gpio(
            *p,
            match level {
                Level::High => Some(true),
                Level::Low => Some(false),
                Level::Release => None,
            },
        )?,
        Action::Gpio {
            pin: PinRef::Name(_),
            ..
        } => return Err(InputError::InvalidArgument("unresolved pin".into())),
        Action::Button { name, pressed } => board.set_button(name, *pressed)?,
        Action::Temperature(c) => board.set_temperature(*c)?,
        Action::Adc { channel, volts } => board.set_adc_voltage(*channel, *volts)?,
        Action::Supply { name, volts } => {
            let caps = board.input_capabilities();
            let supply = caps
                .supply(name)
                .ok_or_else(|| InputError::InvalidArgument(format!("supply {name}")))?;
            board.set_adc_voltage(supply.channel, volts / f64::from(supply.divider))?
        }
        Action::Can(x) => x
            .apply(
                board
                    .can()
                    .ok_or_else(|| InputError::Unsupported("CAN".into()))?,
            )
            .map_err(InputError::InvalidArgument)?,
        Action::Spi(x) => board.spi_transfer(x.clone())?,
        Action::I2c(x) => board.i2c_transfer(x.clone())?,
        Action::Reset => board.reset()?,
        Action::Usb(UsbInput::Peer { spec, bytes }) => board.usb_peer(spec, bytes)?,
        Action::Usb(input) => {
            let host = board
                .usb()
                .ok_or_else(|| InputError::Unsupported("USB connector".into()))?;
            match input {
                UsbInput::Peer { .. } => unreachable!(),
                UsbInput::Event(e) => host
                    .bus_event(*e)
                    .map_err(|e| InputError::InvalidArgument(e.into()))?,
                UsbInput::Transfer(t) => host
                    .submit(t.clone())
                    .map_err(|e| InputError::InvalidArgument(e.into()))?,
                UsbInput::Expect(bytes) => {
                    let got = host.result();
                    if got.as_ref() != Some(&Ok(bytes.clone())) {
                        return Err(InputError::InvalidArgument(format!(
                            "USB expected {bytes:?}, got {got:?}"
                        )));
                    }
                }
                UsbInput::Cable(v) => host.set_cable(*v),
                UsbInput::Dtr(v) => host.set_dtr(*v),
                UsbInput::Serial(bytes) => {
                    let n = host.send(bytes);
                    out.delivered.extend(bytes[..n].iter().map(|&b| (b, None)));
                    if n < bytes.len() {
                        // Retry on a virtual deadline even when no other input is due.
                        out.continuation = Some(ResolvedEvent {
                            tick: now.checked_add(125_000).ok_or_else(|| {
                                InputError::InvalidArgument("USB retry tick overflow".into())
                            })?,
                            action: Action::Usb(UsbInput::Serial(bytes[n..].to_vec())),
                            ..*ev
                        });
                    }
                }
            }
        }
        Action::Ethernet(input) => {
            use crate::ethernet::PushError;
            let host = board
                .ethernet()
                .ok_or_else(|| InputError::Unsupported("Ethernet".into()))?;
            match input {
                EthernetInput::Cable(plugged) => host.set_cable(*plugged),
                EthernetInput::Frame(data) => match host.push_frame(data.clone()) {
                    Ok(()) => {}
                    Err(PushError::Unplugged) => out.warnings.push(format!(
                        "tick {now}: Ethernet frame dropped: cable unplugged"
                    )),
                    Err(e) => return Err(InputError::InvalidArgument(e.to_string())),
                },
            }
        }
        Action::Fault(Fault::UartRx { port, bytes, error }) => {
            apply_paced(board, ev, now, &mut out, *port, bytes, None, Some(*error))?;
        }
        Action::Fault(fault) => board.inject_fault(fault)?,
        Action::Uart { port, bytes, baud } => {
            apply_paced(board, ev, now, &mut out, *port, bytes, *baud, None)?;
        }
    }
    Ok(out)
}

fn apply_paced<B: BoardInput + BoardSignals + ?Sized>(
    board: &mut B,
    ev: &ResolvedEvent,
    now: u64,
    out: &mut ApplyOutcome,
    port: u8,
    bytes: &[u8],
    baud: Option<u32>,
    error: Option<crate::fault::UartLineError>,
) -> Result<(), InputError> {
    if port >= 8 || board.input_capabilities().paced_uart_ports & (1 << port) == 0 {
        return Err(InputError::Unsupported(format!("paced UART {port}")));
    }
    if let Some(kind) = error {
        if (kind == crate::fault::UartLineError::Break && !bytes.is_empty())
            || (kind != crate::fault::UartLineError::Break && bytes.is_empty())
        {
            return Err(InputError::InvalidArgument("UART error bytes".into()));
        }
        if !board
            .fault_capabilities()
            .uart_rx_errors
            .iter()
            .any(|(p, kinds)| *p == port && kinds.contains(&kind))
        {
            return Err(InputError::Unsupported(format!("UART {port} {kind:?}")));
        }
    }
    if let Some(baud) = baud {
        board.set_uart_rx_baud_override(port, Some(baud))
    }
    let break_byte = [0u8];
    let wire_bytes = if error == Some(crate::fault::UartLineError::Break) {
        &break_byte[..]
    } else {
        bytes
    };
    for (i, &byte) in wire_bytes.iter().enumerate() {
        let accept = match error {
            Some(error) => board.push_uart_rx_paced_error(port, byte, error),
            None => board.push_uart_rx_paced(port, byte),
        };
        match accept {
            UartRxAccept::Accepted { due_tick } => out.delivered.push((byte, due_tick)),
            UartRxAccept::QueueFull { retry_tick } => {
                if retry_tick <= now {
                    return Err(InputError::InvalidArgument(
                        "UART retry tick does not advance".into(),
                    ));
                }
                out.continuation = Some(ResolvedEvent {
                    tick: retry_tick,
                    seq: ev.seq,
                    source: ev.source,
                    index: ev.index,
                    action: match error {
                        Some(error) => Action::Fault(Fault::UartRx {
                            port,
                            bytes: if error == crate::fault::UartLineError::Break {
                                Vec::new()
                            } else {
                                wire_bytes[i..].to_vec()
                            },
                            error,
                        }),
                        None => Action::Uart {
                            port,
                            bytes: wire_bytes[i..].to_vec(),
                            baud,
                        },
                    },
                });
                break;
            }
            reject => {
                out.warnings.push(format!(
                    "tick {now}: {} UART byte(s) dropped: {}",
                    wire_bytes.len() - i,
                    reject.reject_reason().unwrap_or("unknown reason")
                ));
                break;
            }
        }
    }
    Ok(())
}
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedEntry {
    pub applied_tick: u64,
    pub source: usize,
    pub index: usize,
    pub action: Action,
    pub delivered: Vec<(u8, Option<u64>)>,
    pub continuation: Option<ResolvedEvent>,
    pub warnings: Vec<String>,
}
#[derive(Debug, Default, Clone)]
pub struct AppliedLog {
    pub entries: Vec<AppliedEntry>,
    pub events: Vec<InputEvent>,
    pub warnings: Vec<String>,
}
impl AppliedLog {
    pub fn record(&mut self, ev: &ResolvedEvent, now: u64, out: &ApplyOutcome) {
        if matches!(ev.action, Action::Usb(UsbInput::Serial(_))) && out.delivered.is_empty() {
            return;
        }
        self.entries.push(AppliedEntry {
            applied_tick: now,
            source: ev.source,
            index: ev.index,
            action: ev.action.clone(),
            delivered: out.delivered.clone(),
            continuation: out.continuation.clone(),
            warnings: out.warnings.clone(),
        });
        self.warnings.extend(out.warnings.iter().cloned());
        let action = match &ev.action {
            Action::Usb(UsbInput::Serial(_)) => Action::Usb(UsbInput::Serial(
                out.delivered.iter().map(|p| p.0).collect(),
            )),
            Action::Ethernet(EthernetInput::Frame(_)) if !out.warnings.is_empty() => return,
            Action::Uart { port, baud, .. } => {
                if out.delivered.is_empty() && (baud.is_none() || out.continuation.is_some()) {
                    return;
                }
                Action::Uart {
                    port: *port,
                    bytes: out.delivered.iter().map(|(b, _)| *b).collect(),
                    baud: *baud,
                }
            }
            Action::Fault(Fault::UartRx { port, error, .. }) => {
                if out.delivered.is_empty() {
                    return;
                }
                Action::Fault(Fault::UartRx {
                    port: *port,
                    bytes: if *error == crate::fault::UartLineError::Break {
                        Vec::new()
                    } else {
                        out.delivered.iter().map(|(b, _)| *b).collect()
                    },
                    error: *error,
                })
            }
            a => a.clone(),
        };
        self.events.push(InputEvent {
            at: At::Tick(now),
            action,
        })
    }
    pub fn to_script(&self) -> InputScript {
        InputScript {
            version: 1,
            events: self.events.clone(),
        }
    }
}

pub(crate) fn source_label(source: usize, index: usize) -> String {
    if source == crate::record::session::HOST_SOURCE {
        format!("host input {}", index.saturating_add(1))
    } else if source == crate::record::session::SCENARIO_SOURCE {
        format!("scenario request {}", index.saturating_add(1))
    } else {
        format!(
            "source {} event {}",
            source.saturating_add(1),
            index.saturating_add(1)
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::fault::Fault;
    #[test]
    fn new_faults_record_resolved_arguments() {
        let mut log = AppliedLog::default();
        for (index, action) in [
            Action::Fault(Fault::RegXor {
                core: 1,
                reg: "sp".into(),
                xor: 4,
            }),
            Action::Fault(Fault::FlashXor {
                addr: 0x1000_0100,
                xor: 1,
            }),
        ]
        .into_iter()
        .enumerate()
        {
            log.record(
                &ResolvedEvent {
                    tick: 2,
                    seq: index as u64,
                    source: 0,
                    index,
                    action,
                },
                3,
                &ApplyOutcome {
                    delivered: vec![],
                    continuation: None,
                    warnings: vec![],
                },
            );
        }
        let script = log.to_script();
        assert!(script.events.iter().all(|event| event.at == At::Tick(3)));
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
    }
    proptest::proptest! {
        #[test]
        fn constant_clock_order(
            items in proptest::collection::vec((proptest::bool::ANY, 0u64..200), 0..100),
            hz in 1_000_000u64..10_000_000,
        ) {
            let mut expected = vec![];
            let events = items.into_iter().enumerate().map(|(index, (timed, n))| {
                let fs = u128::from(n) * 10_000_000;
                let tick = n % 20;
                expected.push((if timed { fs_to_tick_ceil(fs, hz).unwrap() } else { tick }, index));
                let at = if timed { At::Fs(fs) } else { At::Tick(tick) };
                InputEvent { at, action: Action::Reset }
            }).collect::<Vec<_>>();
            expected.sort_by_key(|e| e.0);
            let timeline = Timeline::new(0, hz);
            for clock in [None, Some(&timeline)] {
                let mut schedule = InputSchedule::new(vec![events.clone()], hz, &|_| None).unwrap();
                let actual = (0..=21).step_by(3).flat_map(|now| schedule.pop_due(now, clock))
                    .map(|e| (e.tick, e.index)).collect::<Vec<_>>();
                proptest::prop_assert_eq!(&actual, &expected);
            }
        }
    }
    #[test]
    fn fault_order_and_unsupported_board() {
        let fault = Action::Fault(Fault::SramXor {
            addr: 0x2000_0000,
            xor: 1,
        });
        let mut schedule = InputSchedule::new(
            vec![vec![
                InputEvent {
                    at: At::Tick(2),
                    action: fault.clone(),
                },
                InputEvent {
                    at: At::Tick(2),
                    action: Action::Reset,
                },
            ]],
            1,
            &|_| None,
        )
        .unwrap();
        let due = schedule.pop_due(2, None);
        assert_eq!(due[0].action, fault);
        assert_eq!(due[1].action, Action::Reset);
        let mut board = Fake { calls: Vec::new() };
        assert!(matches!(
            apply(&mut board, &due[0], 2),
            Err(InputError::Unsupported(_))
        ));
        let schedule = InputSchedule::new(
            vec![vec![InputEvent {
                at: At::Tick(2),
                action: fault.clone(),
            }]],
            1,
            &|_| None,
        )
        .unwrap();
        assert!(
            schedule
                .validate(
                    &InputCapabilities::default(),
                    &Default::default(),
                    &[],
                    "fake",
                    false
                )
                .is_err()
        );
        let caps = crate::fault::FaultCapabilities {
            registers: vec![],
            flash: vec![],
            sram: vec![crate::fault::MemRegion {
                name: "SRAM".into(),
                base: 0x2000_0000,
                len: 1,
            }],
            watchdog_reset: false,
            uart_rx_errors: vec![],
            dma_channels: 0,
        };
        assert!(
            schedule
                .validate(&InputCapabilities::default(), &caps, &[], "fake", false)
                .is_ok()
        );
    }
    #[test]
    fn recorded_fault_uses_applied_boundary_tick() {
        let fault = Action::Fault(Fault::SramXor {
            addr: 0x2000_0000,
            xor: 1,
        });
        let mut log = AppliedLog::default();
        let ev = ResolvedEvent {
            tick: 3,
            seq: 0,
            source: 0,
            index: 0,
            action: fault.clone(),
        };
        log.record(
            &ev,
            5,
            &ApplyOutcome {
                delivered: vec![],
                continuation: None,
                warnings: vec![],
            },
        );
        assert_eq!(log.entries[0].applied_tick, 5);
        assert_eq!(
            log.to_script().events,
            vec![InputEvent {
                at: At::Tick(5),
                action: fault
            }]
        );
    }
    #[test]
    fn validate_scenario_source_without_a_name() {
        let mut schedule = InputSchedule::new(vec![], 1_000_000, &|_| None).unwrap();
        schedule.push_continuation(ResolvedEvent {
            tick: 4,
            seq: 0,
            source: crate::record::session::SCENARIO_SOURCE,
            index: 2,
            action: Action::Reset,
        });
        let error = schedule
            .validate(
                &InputCapabilities::default(),
                &Default::default(),
                &[],
                "fake",
                false,
            )
            .unwrap_err();
        assert!(error.contains("scenario request 3"), "{error}");
    }
    struct Fake {
        calls: Vec<String>,
    }
    impl BoardInput for Fake {
        fn push_uart_rx(&mut self, _: u8, _: u8) {}
        fn push_uart_rx_paced(&mut self, _: u8, _: u8) -> UartRxAccept {
            UartRxAccept::Accepted { due_tick: Some(10) }
        }

        fn input_capabilities(&self) -> InputCapabilities {
            InputCapabilities {
                gpio_drive_mask: u64::MAX,
                gpio_drive_upper: 0,
                paced_uart_ports: 1,
                ..Default::default()
            }
        }
        fn drive_gpio(&mut self, p: u8, l: Option<bool>) -> Result<(), InputError> {
            self.calls.push(format!("{p}:{l:?}"));
            Ok(())
        }
    }
    impl BoardSignals for Fake {}

    #[test]
    fn stable_source_order_and_record() {
        let events = vec![
            vec![InputEvent {
                at: At::Tick(2),
                action: Action::Gpio {
                    pin: PinRef::Number(1),
                    level: Level::High,
                },
            }],
            vec![InputEvent {
                at: At::Tick(2),
                action: Action::Gpio {
                    pin: PinRef::Number(2),
                    level: Level::Low,
                },
            }],
        ];
        let mut schedule = InputSchedule::new(events, 125_000_000, &|_| None).unwrap();
        let mut board = Fake { calls: Vec::new() };
        let mut log = AppliedLog::default();
        for ev in schedule.pop_due(2, None) {
            let out = apply(&mut board, &ev, 2).unwrap();
            log.record(&ev, 2, &out)
        }
        assert_eq!(board.calls, vec!["1:Some(true)", "2:Some(false)"]);
        assert_eq!(log.to_script().events.len(), 2)
    }
}
#[cfg(test)]
mod continuation_tests {
    use super::*;
    #[test]
    fn continuation_follows_existing_events_at_retry_tick() {
        let reset = InputEvent {
            at: At::Tick(5),
            action: Action::Reset,
        };
        let mut schedule = InputSchedule::new(vec![vec![reset]], 1, &|_| None).unwrap();
        schedule.push_continuation(ResolvedEvent {
            tick: 5,
            seq: 0,
            source: 1,
            index: 0,
            action: Action::Button {
                name: "SW".into(),
                pressed: true,
            },
        });
        let due = schedule.pop_due(5, None);
        assert!(matches!(due[0].action, Action::Reset));
        assert!(matches!(due[1].action, Action::Button { .. }));
    }
}
#[cfg(test)]
mod recording_tests {
    use super::*;
    use crate::board_io::{GpioDrive, InputCapabilities, UartLineConfig};
    struct Fake {
        gpio: GpioDrive,
    }
    impl BoardInput for Fake {
        fn push_uart_rx(&mut self, _: u8, _: u8) {}

        fn input_capabilities(&self) -> InputCapabilities {
            InputCapabilities {
                gpio_drive_mask: 1,
                gpio_drive_upper: 0,
                ..Default::default()
            }
        }
        fn drive_gpio(&mut self, pin: u8, level: Option<bool>) -> Result<(), InputError> {
            if pin != 0 {
                return Err(InputError::InvalidArgument("pin".into()));
            }
            self.gpio.drive = u64::from(level.is_some());
            self.gpio.level = u64::from(level == Some(true));
            Ok(())
        }
    }

    impl BoardSignals for Fake {
        fn external_gpio_drive(&self) -> GpioDrive {
            self.gpio
        }
        fn uart_rx_line_config(&self, _: u8) -> Option<UartLineConfig> {
            None
        }
    }
    #[test]
    fn recorded_script_replays_at_same_boundaries() {
        let source = vec![
            InputEvent {
                at: At::Fs(1),
                action: Action::Gpio {
                    pin: PinRef::Name("GP0".into()),
                    level: Level::High,
                },
            },
            InputEvent {
                at: At::Tick(4),
                action: Action::Gpio {
                    pin: PinRef::Number(0),
                    level: Level::Release,
                },
            },
        ];
        let mut schedule = InputSchedule::new(
            vec![source],
            125_000_000,
            &crate::board_io::default_pin_by_name,
        )
        .unwrap();
        let mut fake = Fake {
            gpio: GpioDrive::default(),
        };
        let mut log = AppliedLog::default();
        for tick in [0, 1, 4] {
            for ev in schedule.pop_due(tick, None) {
                let outcome = apply(&mut fake, &ev, tick).unwrap();
                log.record(&ev, tick, &outcome);
            }
        }
        let text = log.to_script().to_toml().unwrap();
        let loaded = InputScript::from_toml(&text).unwrap();
        let mut replay = InputSchedule::new(vec![loaded.events], 125_000_000, &|_| None).unwrap();
        let boundaries = [0, 1, 4]
            .into_iter()
            .flat_map(|tick| replay.pop_due(tick, None).into_iter().map(move |_| tick))
            .collect::<Vec<_>>();
        assert_eq!(boundaries, vec![1, 4]);
    }
}
#[cfg(test)]
mod paced_uart_tests {
    use super::*;
    use crate::board_io::InputCapabilities;
    use crate::fault::UartLineError;
    struct Full {
        pushes: usize,
    }
    impl BoardInput for Full {
        fn push_uart_rx(&mut self, _: u8, _: u8) {
            panic!("immediate path must not be used")
        }
        fn push_uart_rx_paced(&mut self, _: u8, _: u8) -> UartRxAccept {
            self.pushes += 1;
            if self.pushes == 2 {
                UartRxAccept::QueueFull { retry_tick: 7 }
            } else {
                UartRxAccept::Accepted { due_tick: Some(6) }
            }
        }
        fn push_uart_rx_paced_error(
            &mut self,
            port: u8,
            byte: u8,
            _: UartLineError,
        ) -> UartRxAccept {
            self.push_uart_rx_paced(port, byte)
        }

        fn fault_capabilities(&self) -> crate::fault::FaultCapabilities {
            crate::fault::FaultCapabilities {
                registers: vec![],
                flash: vec![],
                uart_rx_errors: vec![(0, vec![UartLineError::Framing])],
                ..Default::default()
            }
        }
        fn input_capabilities(&self) -> InputCapabilities {
            InputCapabilities {
                paced_uart_ports: 1,
                ..Default::default()
            }
        }
    }
    impl BoardSignals for Full {}

    #[test]
    fn queue_full_keeps_only_remaining_bytes() {
        let mut board = Full { pushes: 0 };
        let ev = ResolvedEvent {
            tick: 5,
            seq: 0,
            source: 0,
            index: 0,
            action: Action::Uart {
                port: 0,
                bytes: vec![1, 2, 3],
                baud: None,
            },
        };
        let out = apply(&mut board, &ev, 5).unwrap();
        assert_eq!(out.delivered, vec![(1, Some(6))]);
        let continuation = out.continuation.unwrap();
        assert_eq!(continuation.tick, 7);
        assert!(matches!(continuation.action, Action::Uart { bytes, .. } if bytes == vec![2, 3]));
    }
    #[test]
    fn queue_full_keeps_error_with_remaining_frames() {
        let mut board = Full { pushes: 0 };
        let ev = ResolvedEvent {
            tick: 5,
            seq: 0,
            source: 0,
            index: 0,
            action: Action::Fault(Fault::UartRx {
                port: 0,
                bytes: vec![1, 2, 3],
                error: UartLineError::Framing,
            }),
        };
        let out = apply(&mut board, &ev, 5).unwrap();
        assert_eq!(out.delivered, vec![(1, Some(6))]);
        assert!(
            matches!(out.continuation.unwrap().action, Action::Fault(Fault::UartRx { bytes, error: UartLineError::Framing, .. }) if bytes == vec![2, 3])
        );
    }
    #[test]
    fn recorded_uart_error_continuation_round_trips() {
        let mut board = Full { pushes: 0 };
        let event = ResolvedEvent {
            tick: 5,
            seq: 0,
            source: 0,
            index: 0,
            action: Action::Fault(Fault::UartRx {
                port: 0,
                bytes: vec![1, 2, 3],
                error: UartLineError::Framing,
            }),
        };
        let first = apply(&mut board, &event, 5).unwrap();
        let continuation = first.continuation.clone().unwrap();
        let second = apply(&mut board, &continuation, 7).unwrap();
        let mut log = AppliedLog::default();
        log.record(&event, 5, &first);
        log.record(&continuation, 7, &second);
        let script = log.to_script();
        assert_eq!(script.events.len(), 2);
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
    }
    #[test]
    fn fault_capabilities_reject_wrong_port_and_error_kind() {
        let caps = crate::fault::FaultCapabilities {
            registers: vec![],
            flash: vec![],
            uart_rx_errors: vec![(0, vec![UartLineError::Framing])],
            ..Default::default()
        };
        for (port, error, supported) in [
            (0, UartLineError::Framing, true),
            (1, UartLineError::Framing, false),
            (0, UartLineError::Noise, false),
        ] {
            let schedule = InputSchedule::new(
                vec![vec![InputEvent {
                    at: At::Tick(1),
                    action: Action::Fault(Fault::UartRx {
                        port,
                        bytes: vec![1],
                        error,
                    }),
                }]],
                1,
                &|_| None,
            )
            .unwrap();
            assert_eq!(
                schedule
                    .validate(
                        &InputCapabilities {
                            paced_uart_ports: 1,
                            ..Default::default()
                        },
                        &caps,
                        &[],
                        "fake",
                        false
                    )
                    .is_ok(),
                supported
            );
        }
    }
}
#[cfg(test)]
mod applied_metadata_tests {
    use super::*;
    #[test]
    fn rejected_uart_remains_in_applied_log_but_not_recording() {
        let ev = ResolvedEvent {
            tick: 3,
            seq: 4,
            source: 1,
            index: 2,
            action: Action::Uart {
                port: 0,
                bytes: vec![42],
                baud: None,
            },
        };
        let outcome = ApplyOutcome {
            delivered: vec![],
            continuation: None,
            warnings: vec!["tick 3: receiver disabled".into()],
        };
        let mut log = AppliedLog::default();
        log.record(&ev, 3, &outcome);
        assert_eq!(log.entries.len(), 1);
        assert_eq!(log.entries[0].source, 1);
        assert_eq!(log.entries[0].index, 2);
        assert_eq!(log.entries[0].applied_tick, 3);
        assert_eq!(log.entries[0].warnings, outcome.warnings);
        assert!(log.to_script().events.is_empty());
    }

    #[test]
    fn rejected_uart_records_baud_override_without_bytes() {
        let ev = ResolvedEvent {
            tick: 3,
            seq: 4,
            source: 1,
            index: 2,
            action: Action::Uart {
                port: 0,
                bytes: vec![42],
                baud: Some(9_600),
            },
        };
        let outcome = ApplyOutcome {
            delivered: vec![],
            continuation: None,
            warnings: vec!["tick 3: receiver disabled".into()],
        };
        let mut log = AppliedLog::default();
        log.record(&ev, 3, &outcome);
        let script = log.to_script();
        assert_eq!(
            script.events,
            vec![InputEvent {
                at: At::Tick(3),
                action: Action::Uart {
                    port: 0,
                    bytes: vec![],
                    baud: Some(9_600),
                },
            }]
        );
        assert_eq!(
            InputScript::from_toml(&script.to_toml().unwrap()).unwrap(),
            script
        );
        assert_eq!(
            InputScript::from_json(&script.to_json().unwrap()).unwrap(),
            script
        );
    }
}
