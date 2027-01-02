//! A board independent virtual time driver.
//!
//! At each boundary, inputs due at or before the current tick are applied in
//! schedule order, then the board is sampled, then execution advances. A fast
//! `run_until` request never extends beyond the next input tick; an instruction
//! may overshoot that request, in which case the input lands at the overshot
//! boundary. Recording uses `step_one` and samples after every step. `gpioN`
//! is the effective pad level, never Z; `gpioN.in` is the host drive and is Z
//! when released. UART wires are synthesized from bytes and line configuration,
//! rather than observed pad edges.

use crate::board::Board;
use crate::board_io::{BoardInput, BoardSignals};
pub use crate::record::ethernet::{CableFrame, CaptureCounts, FrameSource, FrameTap};
use crate::record::input::{Action, UsbInput};
use crate::record::recorder::{PinSample, Recorder};
use crate::record::replay::{AppliedLog, InputSchedule};
use crate::record::signal::SignalKind;
use crate::record::time::Timeline;
use crate::record::vcd::writer::VcdWriter;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Port count is fixed by the board API's eight-bit UART port mask.
pub const UART_PORTS: usize = 8;
/// Reserved source identifier for requests issued by a scenario.
pub const SCENARIO_SOURCE: usize = usize::MAX;
/// Reserved source identifier for packets replayed from a capture file.
pub const PACKET_SOURCE: usize = usize::MAX - 1;
/// Reserved source identifier for input from a program attached during the run.
pub const HOST_SOURCE: usize = usize::MAX - 2;

/// Execution mode requested by a host; recording always uses single steps.
#[derive(Default)]
pub struct SessionOptions {
    pub step_mode: bool,
}

/// Applied inputs, drained UART output, and any incomplete schedule at stop.
pub struct SessionReport {
    pub applied: AppliedLog,
    pub usb_tx: Vec<u8>,
    pub uart_tx: [Vec<u8>; UART_PORTS],
    pub warnings: Vec<String>,
    pub remaining: usize,
    pub capture: Option<CaptureCounts>,
}

/// Drives a borrowed board while owning its input and waveform state.
pub struct Session<'a> {
    pub(crate) timeline: Option<Timeline>,
    timed_schedule: bool,
    pub(crate) ethernet: crate::record::ethernet::Ethernet<'a>,
    opts: SessionOptions,
    interrupt: Option<Arc<AtomicBool>>,
    schedule: Option<InputSchedule>,
    applied: AppliedLog,
    recorder: Option<Recorder>,
    writer: Option<VcdWriter<Box<dyn Write + 'a>>>,
    initial_sample_pending: bool,
    boundary_input_pending: bool,
    uart_tx: [Vec<u8>; UART_PORTS],
    usb_active: bool,
    usb_tx: Vec<u8>,
    uart_tx_total: usize,
    warnings: Vec<String>,
    pushed_inputs: usize,
    // Scheduled resets bypass the SoC step, so observers learn of them here.
    resets_applied: u64,
    resets_reported: u64,
}

impl<'a> Session<'a> {
    pub fn new(opts: SessionOptions) -> Self {
        Self {
            opts,
            interrupt: None,
            timeline: None,
            timed_schedule: false,
            ethernet: Default::default(),
            schedule: None,
            applied: AppliedLog::default(),
            recorder: None,
            writer: None,
            initial_sample_pending: false,
            boundary_input_pending: false,
            uart_tx: std::array::from_fn(|_| Vec::new()),
            usb_active: false,
            usb_tx: Vec::new(),
            uart_tx_total: 0,
            resets_applied: 0,
            resets_reported: 0,
            warnings: Vec::new(),
            pushed_inputs: 0,
        }
    }
    /// Start tracking clock boundaries and return the current time in attoseconds.
    pub fn track_time<B: Board + ?Sized>(&mut self, board: &B) -> u128 {
        let tick = board.current_tick().0;
        self.timeline
            .get_or_insert_with(|| Timeline::new(tick, board.sys_clk_hz()))
            .time_at(tick)
    }

    /// Cap subsequent runs relative to this boundary, in attoseconds.
    pub fn set_duration<B: Board + ?Sized>(&mut self, board: &B, duration: u128) {
        let end = self.track_time(board).saturating_add(duration);
        self.timeline.as_mut().unwrap().cap_deadline(end);
    }

    /// Keep the clock and pending inputs when a relative run ends.
    pub fn clear_duration(&mut self) {
        if let Some(clock) = &mut self.timeline {
            clock.clear_deadline();
        }
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        self.timeline.as_ref()
    }

    pub fn has_duration(&self) -> bool {
        self.timeline.as_ref().is_some_and(Timeline::has_deadline)
    }

    /// Provisional stop tick, valid until the next clock change.
    pub fn deadline(&self) -> u64 {
        self.timeline
            .as_ref()
            .map_or(u64::MAX, Timeline::deadline_tick)
    }

    pub fn set_interrupt(&mut self, flag: Arc<AtomicBool>) {
        self.interrupt = Some(flag);
    }
    pub fn interrupted(&self) -> bool {
        self.interrupt
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }
    pub fn set_schedule(&mut self, schedule: InputSchedule) {
        self.schedule = Some(schedule);
    }
    /// Record a startup circuit action already applied by the host before firmware load.
    pub fn record_preapplied(&mut self, action: Action, tick: u64) {
        let event = crate::record::replay::ResolvedEvent {
            tick,
            seq: 0,
            source: 0,
            index: self.applied.entries.len(),
            action,
        };
        let outcome = crate::record::replay::ApplyOutcome {
            delivered: Vec::new(),
            continuation: None,
            warnings: Vec::new(),
        };
        self.applied.record(&event, tick, &outcome);
    }
    /// Next event tick, for a host that also has its own stop points.
    pub fn next_stop(&self) -> Option<u64> {
        self.schedule
            .as_ref()
            .and_then(|s| s.next_due(self.timeline.as_ref().filter(|_| self.timed_schedule)))
            .into_iter()
            .chain(self.ethernet.next(self.timeline.as_ref()))
            .min()
    }
    /// Scenario requests with continuations that have not reached an input boundary.
    pub fn pending_scenario_inputs(&self) -> usize {
        self.schedule.as_ref().map_or(0, |schedule| {
            schedule
                .pending()
                .filter(|event| event.source == SCENARIO_SOURCE)
                .count()
        })
    }
    /// Apply inputs already due at the current boundary.
    pub fn apply_due_now<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<(), String> {
        self.ethernet.drain(board, self.timeline.as_mut())?;
        self.boundary_input_pending |= self.apply_due(board)?;
        Ok(())
    }

    /// Apply one scenario request after scheduled inputs at this boundary.
    pub fn push_scenario_input<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        action: Action,
    ) -> Result<usize, String> {
        self.push_input(
            board,
            action,
            SCENARIO_SOURCE,
            std::convert::identity,
            std::convert::identity,
            |e| e.to_string(),
        )
    }

    /// Apply input from an attached program at this boundary.
    pub fn push_host_input<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        action: Action,
    ) -> Result<usize, String> {
        self.push_input(
            board,
            action,
            HOST_SOURCE,
            std::convert::identity,
            std::convert::identity,
            |e| e.to_string(),
        )
    }

    /// Whether UART bytes from this source still wait for room on the port's wire.
    pub fn uart_input_pending(&self, port: u8, source: usize) -> bool {
        self.schedule.as_ref().is_some_and(|schedule| {
            schedule.pending().any(|event| {
                event.source == source
                    && matches!(event.action, Action::Uart { port: p, .. } if p == port)
            })
        })
    }

    /// Host input with the board's original rejection reason.
    pub fn input<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        action: Action,
    ) -> Result<usize, crate::board_io::InputError> {
        use crate::board_io::InputError::{InvalidArgument, Unsupported};
        self.push_input(
            board,
            action,
            HOST_SOURCE,
            InvalidArgument,
            Unsupported,
            std::convert::identity,
        )
    }

    fn push_input<E, B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        action: Action,
        source: usize,
        invalid: fn(String) -> E,
        unsupported: fn(String) -> E,
        rejected: fn(crate::board_io::InputError) -> E,
    ) -> Result<usize, E> {
        self.apply_due_now(board).map_err(invalid)?;
        if let Action::Usb(UsbInput::Serial(bytes)) = &action {
            if self.usb_pending() {
                return Err(invalid("USB busy, accepted 0 bytes".into()));
            }
            let room = board
                .usb()
                .ok_or_else(|| unsupported("no USB connector".into()))?
                .send_capacity();
            if bytes.is_empty() || bytes.len() > room + crate::usb::USB_PENDING {
                return Err(invalid(format!(
                    "USB accepts 1 to {} bytes including pending input",
                    room + crate::usb::USB_PENDING
                )));
            }
        }
        let index = self.pushed_inputs;
        self.pushed_inputs += 1;
        let now = board.current_tick().0;
        let event = crate::record::replay::ResolvedEvent {
            tick: now,
            seq: 0,
            source,
            index,
            action,
        };
        let result = self.ethernet.apply(board, &event, now).map_err(rejected)?;
        if let Action::Uart { port, .. } = event.action
            && let Some(recorder) = self.recorder.as_mut()
        {
            for &(byte, due) in &result.delivered {
                if let Some(cfg) = board.uart_rx_line_config(port) {
                    recorder
                        .uart_rx(port, byte, now, due, cfg)
                        .map_err(invalid)?;
                }
            }
        }
        self.ethernet
            .input(board, now, &event.action, &result, self.timeline.as_mut())
            .map_err(invalid)?;
        if let Action::Usb(UsbInput::Cable(v)) = event.action {
            self.usb_active = v;
        }
        self.applied.record(&event, now, &result);
        if let Some(next) = result.continuation {
            if let Some(schedule) = self.schedule.as_mut() {
                schedule.push_continuation(next);
            } else {
                let mut schedule = InputSchedule::new(vec![], board.sys_clk_hz(), &|_| None)
                    .map_err(|e| invalid(e.to_string()))?;
                schedule.push_continuation(next);
                self.schedule = Some(schedule);
            }
        }
        self.boundary_input_pending = true;
        Ok(index)
    }

    /// Applied entries remain available until `finish`, including continuation attempts.
    pub fn applied_log(&self) -> &AppliedLog {
        &self.applied
    }

    /// Non-destructive UART output tee; an out-of-range port returns an empty slice.
    pub fn uart_tx(&self, port: u8) -> &[u8] {
        self.uart_tx.get(port as usize).map_or(&[], Vec::as_slice)
    }
    /// Total bytes retained by the UART tee.
    pub fn uart_tx_total(&self) -> usize {
        self.uart_tx_total
    }
    /// Apply tick-zero inputs before writing the VCD initial values.
    pub fn start_recording<B: Board + BoardInput + BoardSignals + ?Sized, W: Write + 'a>(
        &mut self,
        board: &mut B,
        writer: W,
        selection: Vec<SignalKind>,
    ) -> Result<(), String> {
        if self.writer.is_some() {
            return Err("recording already started".into());
        }
        let mut recorder = Recorder::new(selection.clone());
        self.apply_due(board)?;
        let name = board
            .board_name()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>();
        let mut sink = VcdWriter::new(
            Box::new(writer) as Box<dyn Write>,
            &name,
            board.sys_clk_hz(),
            &selection,
            &selection
                .iter()
                .filter_map(|kind| {
                    if let SignalKind::Pad(pin) = kind {
                        let label = board.pin_label(*pin);
                        (label != kind.canonical()).then_some((*pin, label))
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>(),
        )
        .map_err(|e| e.to_string())?;
        if !crate::record::vcd::writer::Timescale::for_clock(board.sys_clk_hz())?.exact {
            self.warnings
                .push("VCD timestamps quantised to 1 ps for this clock".into());
        }
        sink.begin(&recorder.initial_values(&Self::sample(board)))
            .map_err(|e| e.to_string())?;
        self.recorder = Some(recorder);
        self.writer = Some(sink);
        self.initial_sample_pending = true;
        Ok(())
    }
    fn sample<B: Board + BoardSignals + ?Sized>(board: &B) -> PinSample {
        let gpio = board.gpio_output_state();
        let out = gpio.output;
        let oe = gpio.output_enable;
        PinSample {
            out,
            oe,
            pad: board.gpio_pad_levels().unwrap_or(out & oe),
            drive: board.external_gpio_drive(),
        }
    }
    fn apply_due<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<bool, String> {
        let now = board.current_tick().0;
        let Some(schedule) = self.schedule.as_mut() else {
            return self
                .ethernet
                .deliver(board, now, &mut self.applied, self.timeline.as_mut());
        };
        if !self.timed_schedule && schedule.has_times() && board.stops_at_clock_changes() {
            self.timeline
                .get_or_insert_with(|| Timeline::new(now, board.sys_clk_hz()));
            self.timed_schedule = true;
        }
        let due = schedule.pop_due(now, self.timeline.as_ref().filter(|_| self.timed_schedule));
        let applied = !due.is_empty();
        for mut event in due {
            loop {
                let serial = matches!(event.action, Action::Usb(UsbInput::Serial(_)));
                if serial {
                    let Some(next) = schedule.serial_turn(event) else {
                        break;
                    };
                    event = next;
                }
                let result = self.ethernet.apply(board, &event, now).map_err(|e| {
                    format!(
                        "{} at tick {}: {e}",
                        crate::record::replay::source_label(event.source, event.index),
                        event.tick
                    )
                })?;
                if let Action::Uart { port, .. } = event.action
                    && let Some(recorder) = self.recorder.as_mut()
                {
                    for &(byte, due) in &result.delivered {
                        if let Some(cfg) = board.uart_rx_line_config(port) {
                            recorder.uart_rx(port, byte, now, due, cfg)?;
                        } else {
                            self.warnings
                                .push(format!("UART {port} RX configuration unavailable"));
                        }
                    }
                }
                if matches!(
                    event.action,
                    Action::Reset | Action::Fault(crate::fault::Fault::WatchdogReset)
                ) {
                    self.resets_applied += 1;
                }
                self.ethernet
                    .input(board, now, &event.action, &result, self.timeline.as_mut())?;
                if let Action::Usb(UsbInput::Cable(v)) = event.action {
                    self.usb_active = v;
                }
                self.applied.record(&event, now, &result);
                if let Some(next) = result.continuation {
                    schedule.push_continuation(next);
                } else if serial && let Some(next) = schedule.next_serial() {
                    event = next;
                    continue;
                }
                break;
            }
        }
        Ok(self
            .ethernet
            .deliver(board, now, &mut self.applied, self.timeline.as_mut())?
            || applied)
    }
    pub fn resume_usb<B: BoardInput + ?Sized>(&mut self, board: &mut B) {
        self.usb_active = board.usb().is_some_and(|h| h.cable_plugged());
    }
    pub fn usb_tx(&self) -> &[u8] {
        &self.usb_tx
    }
    pub fn prune_usb(&mut self, n: usize) {
        self.usb_tx.drain(..n);
    }
    pub fn prune_uart(&mut self, port: u8, n: usize) {
        self.uart_tx[port as usize].drain(..n);
    }
    pub fn usb_pending(&self) -> bool {
        self.schedule
            .as_ref()
            .is_some_and(InputSchedule::usb_pending)
    }
    fn drain_uart<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        now: u64,
    ) -> Result<(), String> {
        if self.usb_active
            && let Some(h) = board.usb()
        {
            self.usb_tx.extend(h.receive());
        }
        for port in 0..UART_PORTS as u8 {
            for byte in board.drain_uart_tx(port) {
                self.uart_tx[port as usize].push(byte);
                self.uart_tx_total += 1;
                if let Some(recorder) = self.recorder.as_mut() {
                    recorder.uart_tx(now, port, byte, board.uart_tx_line_config(port))?;
                }
            }
        }
        Ok(())
    }
    fn record_sample<B: Board + BoardSignals + ?Sized>(&mut self, board: &B) -> Result<(), String> {
        if let (Some(recorder), Some(writer)) = (self.recorder.as_mut(), self.writer.as_mut()) {
            let tick = board.current_tick().0;
            let hz = board.sys_clk_hz();
            if hz != writer.clock_hz() {
                // Queued UART edges can predate the boundary that changed HCLK.
                recorder.flush_until(tick, writer)?;
                if writer.set_clock(tick, hz).map_err(|e| e.to_string())? {
                    self.warnings.push(
                        "VCD timestamps quantised to the initial timescale after clock change"
                            .into(),
                    );
                }
            }
            recorder.sample(tick, &Self::sample(board), writer)?;
        }
        Ok(())
    }
    /// Execute one board step, including both surrounding input boundaries.
    pub fn step<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<bool, String> {
        self.step_inner(board, true, |board, _| Ok(board.step_one()))
    }
    /// Execute one board step while collecting architectural execution events.
    pub fn step_observed<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        obs: &mut dyn crate::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        self.step_inner(board, true, |board, reset| {
            if reset {
                obs.board_reset(board.current_tick().0);
            }
            board.step_one_observed(obs)
        })
    }
    /// Step without applying inputs at the new boundary, so an observer can
    /// sample that boundary before applying scheduled and scenario inputs.
    pub fn step_boundary<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<bool, String> {
        self.step_inner(board, false, |board, _| Ok(board.step_one()))
    }
    fn step_inner<B, F>(
        &mut self,
        board: &mut B,
        apply_final: bool,
        step: F,
    ) -> Result<bool, String>
    where
        B: Board + BoardInput + BoardSignals + ?Sized,
        F: FnOnce(&mut B, bool) -> Result<bool, String>,
    {
        let applied = if !board.is_halted() {
            self.apply_due(board)?
        } else {
            false
        };
        if self.initial_sample_pending {
            self.initial_sample_pending = false;
        } else if applied || self.boundary_input_pending {
            self.record_sample(board)?;
        }
        self.boundary_input_pending = false;
        if board.is_halted() {
            return Ok(false);
        }
        let reset = self.resets_applied != self.resets_reported;
        self.resets_reported = self.resets_applied;
        if !step(board, reset)? {
            self.ethernet.drain(board, self.timeline.as_mut())?;
            return Ok(false);
        }
        let now = board.current_tick().0;
        self.ethernet
            .after_step(board, now, self.timeline.as_mut())?;
        if let (Some(recorder), Some(writer)) = (&mut self.recorder, &mut self.writer) {
            for &(tick, pad, oe) in board.gpio_step_edges() {
                recorder.sample(
                    tick,
                    &PinSample {
                        out: pad & oe,
                        oe,
                        pad,
                        drive: board.external_gpio_drive(),
                    },
                    writer,
                )?;
            }
        }
        self.drain_uart(board, now)?;
        self.record_sample(board)?;
        if apply_final && !board.is_halted() {
            self.boundary_input_pending = self.apply_due(board)?;
        }
        Ok(true)
    }
    /// Advance to a virtual tick limit, stopping early on halt or interruption.
    pub fn run_until<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        limit: u64,
    ) -> Result<(), String> {
        if !self.advance(board, limit)? {
            return Err("board made no progress".into());
        }
        Ok(())
    }

    /// Like run_until, with a distinct false result for a stalled board.
    pub fn advance<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        limit: u64,
    ) -> Result<bool, String> {
        while board.current_tick().0 < limit.min(self.deadline()) && !board.is_halted() {
            if self.interrupted() {
                return Ok(true);
            }
            if self.opts.step_mode || self.recorder.is_some() {
                if !self.step(board)? {
                    return Ok(board.is_halted());
                }
            } else {
                self.apply_due(board)?;
                let mut stop = self
                    .next_stop()
                    .unwrap_or(limit)
                    .min(limit)
                    .min(self.deadline());
                let before = board.current_tick();
                if self.interrupt.is_some() {
                    stop = stop.min(before.0.saturating_add(crate::record::ethernet::MAX_CHUNK));
                }
                self.ethernet
                    .run(board, before, stop, self.timeline.as_mut())?;
                self.drain_uart(board, board.current_tick().0)?;
                if board.current_tick() <= before && !board.is_halted() {
                    return Ok(false);
                }
            }
        }
        if !board.is_halted() {
            self.apply_due(board)?;
        }
        Ok(true)
    }
    /// Whether [`Self::advance_segment`] may run more than one instruction.
    pub(crate) fn runs_segments(&self) -> bool {
        !self.opts.step_mode && self.recorder.is_none()
    }
    /// Advance to a tick, or only until the clock changes or an input is due.
    pub(crate) fn advance_segment<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        limit: u64,
    ) -> Result<(), String> {
        if !self.runs_segments() {
            self.step(board)?;
            return Ok(());
        }
        self.apply_due(board)?;
        let before = board.current_tick();
        self.timeline
            .get_or_insert_with(|| Timeline::new(before.0, board.sys_clk_hz()));
        // An instruction takes the board past a boundary that is too close.
        let stop = self
            .next_stop()
            .map_or(limit, |stop| stop.clamp(before.0 + 1, limit));
        self.ethernet
            .run(board, before, stop, self.timeline.as_mut())?;
        self.drain_uart(board, board.current_tick().0)?;
        if !board.is_halted() {
            self.apply_due(board)?;
        }
        Ok(())
    }
    pub fn take_uart_tx(&mut self, port: u8) -> Vec<u8> {
        self.uart_tx
            .get_mut(port as usize)
            .map(std::mem::take)
            .unwrap_or_default()
    }
    /// End a VCD without losing pending inputs or UART output.
    pub fn finish_recording<B: Board + BoardSignals + ?Sized>(
        &mut self,
        board: &B,
    ) -> Result<(), String> {
        if !self.initial_sample_pending {
            self.record_sample(board)?;
        }
        if let (Some(mut recorder), Some(mut writer)) = (self.recorder.take(), self.writer.take()) {
            let end = recorder.finish(board.current_tick().0, &mut writer)?;
            writer.finish(end).map_err(|e| e.to_string())?;
            self.warnings.append(&mut recorder.warnings);
        }
        Ok(())
    }
    /// Flush synthetic frames and return the applied log and TX tee.
    pub fn finish<B: Board + BoardInput + BoardSignals + ?Sized>(
        mut self,
        board: &mut B,
    ) -> Result<SessionReport, String> {
        self.ethernet.drain(board, self.timeline.as_mut())?;
        if !board.is_halted() {
            self.apply_due(board)?;
        }
        self.drain_uart(board, board.current_tick().0)?;
        self.finish_recording(board)?;
        let remaining = self.schedule.as_ref().map_or(0, InputSchedule::remaining);
        if board.is_halted() && remaining > 0 {
            self.warnings.push(format!(
                "{remaining} input event(s) not applied before halt"
            ));
        }
        self.warnings.extend(self.applied.warnings.iter().cloned());
        let capture = self.ethernet.finish(board, &mut self.warnings)?;
        Ok(SessionReport {
            capture,
            applied: self.applied,
            usb_tx: self.usb_tx,
            uart_tx: self.uart_tx,
            warnings: self.warnings,
            remaining,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Board, GpioSnapshot, LedStates, LoadResult, Registers};
    use crate::board_io::{BoardInput, BoardSignals, GpioDrive, InputCapabilities, InputError};
    use crate::record::input::{Action, At, EthernetInput, InputEvent, Level, PinRef};
    use crate::record::pcap::{self, Packet};
    use crate::time::Tick;
    use std::cell::Cell;

    use crate::ethernet::{EthernetFrame, EthernetHost, LostFrames, PushError};
    impl EthernetHost for Fake {
        fn cable_plugged(&self) -> bool {
            self.plugged
        }
        fn set_cable(&mut self, v: bool) {
            self.plugged = v;
        }
        fn push_frame(&mut self, data: Vec<u8>) -> Result<(), PushError> {
            if !self.plugged {
                return Err(PushError::Unplugged);
            }
            if self.losing {
                self.lost
                    .get_or_insert(LostFrames {
                        count: 0,
                        first: Tick(self.tick),
                    })
                    .count += 1;
            }
            self.pushed.push((self.tick, data[0]));
            Ok(())
        }
        fn take_lost_frames(&mut self) -> Option<LostFrames> {
            self.lost.take()
        }
        fn take_frames(&mut self) -> Vec<EthernetFrame> {
            std::mem::take(&mut self.frames)
        }
    }
    fn frame(end: u64) -> EthernetFrame {
        EthernetFrame {
            start: Tick(end - 2),
            end: Tick(end),
            data: vec![99; 14],
        }
    }
    fn packet(ns: u64, id: u8) -> Packet {
        Packet {
            ns,
            data: vec![id; 14],
        }
    }
    #[test]
    fn duration_crosses_clock_changes_inside_batch() {
        for step_mode in [false, true] {
            for batch in [1, 5, 100] {
                let mut b = board(100);
                b.variable = true;
                b.tick = 10;
                let mut session = Session::new(SessionOptions { step_mode });
                session.set_duration(&b, 7_500_000_000_000);
                while b.tick < session.deadline() {
                    let stop = b.tick + batch;
                    session.run_until(&mut b, stop).unwrap();
                }
                assert_eq!(b.tick, 22);
            }
        }
    }
    #[test]
    fn tap_tracks_clock_and_handover() {
        let make = || {
            let mut b = board(26);
            b.tick = 10;
            b.variable = true;
            b
        };
        let mut b = make();
        let mut s = Session::new(Default::default());
        s.observe_frames(&mut b).unwrap();
        s.run_until(&mut b, 24).unwrap();
        let expected = s.take_observed_frames();
        assert_eq!(expected[0].ns, 6000);

        let mut b = make();
        let mut tap = FrameTap::new(&mut b).unwrap();
        tap.run(&mut b, Tick(24));
        assert_eq!(tap.take(&mut b), expected);

        let mut b = make();
        let mut s = Session::new(Default::default());
        s.observe_frames(&mut b).unwrap();
        s.run_until(&mut b, 16).unwrap();
        let mut continued = s.frame_tap().unwrap();
        assert!(b.step_one());
        continued.after_step(&mut b);
        assert_eq!(continued.take(&mut b), expected);
        continued.run(&mut b, Tick(u64::MAX));
        assert_eq!(b.tick, 26);
        assert!(continued.take(&mut b).is_empty());
    }

    #[test]
    fn tap_single_steps_across_clock_change() {
        let make = || {
            let mut b = board(20);
            b.variable = true;
            b
        };
        let mut b = make();
        let mut s = Session::new(Default::default());
        s.observe_frames(&mut b).unwrap();
        s.run_until(&mut b, 12).unwrap();
        b.frames.push(frame(12));
        s.run_until(&mut b, 20).unwrap();
        let expected = s.take_observed_frames();
        assert_eq!(expected.len(), 2);

        let mut b = make();
        let mut tap = FrameTap::new(&mut b).unwrap();
        while b.tick < 20 {
            let polls = b.polls;
            let hz = b.hz;
            assert!(b.step_one());
            if b.tick == 12 {
                b.frames.push(frame(12));
            }
            tap.after_step(&mut b);
            if b.hz == hz {
                assert_eq!(b.polls, polls);
            }
        }
        assert_eq!(tap.take(&mut b), expected);
    }

    #[test]
    fn tap_tracks_reset_between_runs() {
        let make = || {
            let mut b = board(26);
            b.variable = true;
            b
        };
        let mut b = make();
        let mut s = Session::new(Default::default());
        s.observe_frames(&mut b).unwrap();
        s.run_until(&mut b, 16).unwrap();
        s.push_scenario_input(&mut b, Action::Reset).unwrap();
        s.run_until(&mut b, 24).unwrap();
        let expected = s.take_observed_frames();
        assert_eq!(expected[0].ns, 17_000);

        let mut b = make();
        let mut tap = FrameTap::new(&mut b).unwrap();
        tap.run(&mut b, Tick(16));
        b.reset().unwrap();
        tap.sync(&mut b);
        tap.run(&mut b, Tick(24));
        assert_eq!(tap.take(&mut b), expected);
    }

    #[test]
    fn observation_and_capture_share_the_cable() {
        for capture_first in [true, false] {
            let mut b = board(100);
            b.tick = 3;
            b.plugged = true;
            b.frames.push(frame(2));
            let mut bytes = vec![];
            let mut s = Session::new(Default::default());
            let advance = |b: &mut Fake| {
                b.tick = 6;
                b.frames.push(frame(5));
            };
            if capture_first {
                s.start_capture(&mut b, &mut bytes).unwrap();
                advance(&mut b);
                s.observe_frames(&mut b).unwrap();
            } else {
                s.observe_frames(&mut b).unwrap();
                advance(&mut b);
                s.start_capture(&mut b, &mut bytes).unwrap();
            }
            b.frames.push(frame(6));
            s.apply_due_now(&mut b).unwrap();
            s.push_scenario_input(&mut b, Action::Ethernet(EthernetInput::Frame(vec![1; 14])))
                .unwrap();
            let seen = s.take_observed_frames();
            assert!(s.take_observed_frames().is_empty());
            s.finish(&mut b).unwrap();
            let all = [packet(2000, 99), packet(3000, 99), packet(3000, 1)];
            assert_eq!(
                pcap::parse(&bytes).unwrap(),
                all[usize::from(!capture_first)..]
            );
            assert_eq!(seen.last().unwrap().source, FrameSource::Host);
            assert_eq!(seen[0].source, FrameSource::Firmware);
            assert_eq!(
                seen.into_iter()
                    .map(|f| Packet {
                        ns: f.ns,
                        data: f.data
                    })
                    .collect::<Vec<_>>(),
                all[usize::from(capture_first)..]
            );
        }
    }

    #[test]
    fn losses_since_first_push_are_taken_once() {
        let mut b = board(100);
        b.plugged = true;
        b.losing = true;
        b.push_frame(vec![1; 14]).unwrap();
        let mut s = Session::new(Default::default());
        assert!(s.take_lost_frame_warning(&mut b).is_none());
        assert_eq!(b.lost.unwrap().count, 1);
        for _ in 0..2 {
            s.push_scenario_input(&mut b, Action::Ethernet(EthernetInput::Frame(vec![1; 14])))
                .unwrap();
        }
        assert!(
            s.take_lost_frame_warning(&mut b)
                .unwrap()
                .starts_with("2 Ethernet")
        );
        assert!(s.take_lost_frame_warning(&mut b).is_none());
        b.push_frame(vec![1; 14]).unwrap();
        assert!(s.finish(&mut b).unwrap().warnings[0].starts_with("1 Ethernet"));
    }

    #[test]
    fn session_host_losses() {
        for losing in [false, true] {
            let mut b = board(100);
            b.plugged = true;
            b.losing = losing;
            b.lost = Some(LostFrames {
                count: 5,
                first: Tick(0),
            });
            b.tick = 7;
            let mut s = Session::new(Default::default());
            s.push_scenario_input(&mut b, Action::Ethernet(EthernetInput::Frame(vec![1; 60])))
                .unwrap();
            s.start_packets(&b, vec![packet(0, 2)], 0).unwrap();
            let report = s.finish(&mut b).unwrap();
            assert_eq!(report.applied.events.len(), 2);
            if losing {
                assert_eq!(
                    report.warnings,
                    [
                        "2 Ethernet frame(s) sent by the host did not reach the firmware: link not up or MAC stopped, first lost at tick 7"
                    ]
                );
            } else {
                assert!(report.warnings.is_empty());
            }
        }
    }

    #[test]
    fn packet_clock_changes_and_replay() {
        let mut events = vec![InputEvent {
            at: At::Tick(12),
            action: Action::Ethernet(EthernetInput::Cable(true)),
        }];
        let mut reference = None;
        for (step_mode, replay) in [(true, false), (false, false), (false, true)] {
            let mut b = board(100);
            b.tick = 10;
            b.variable = true;
            b.frames.push(frame(8));
            let mut bytes = vec![];
            let mut s = Session::new(SessionOptions { step_mode });
            s.set_schedule(InputSchedule::new(vec![events.clone()], b.hz, &|_| None).unwrap());
            if !replay {
                let packets = [100, 4100, 4000, 6100, 8100]
                    .into_iter()
                    .enumerate()
                    .map(|(i, ns)| packet(ns, i as u8))
                    .collect();
                s.start_packets(&b, packets, 2_000_000_000).unwrap();
            }
            s.start_capture(&mut b, &mut bytes).unwrap();
            s.observe_frames(&mut b).unwrap();
            s.run_until(&mut b, 26).unwrap();
            let observed = s.take_observed_frames();
            let report = s.finish(&mut b).unwrap();
            assert_eq!(b.pushed, [(12, 0), (18, 1), (18, 2), (22, 3), (24, 4)]);
            assert_eq!(
                report.capture.unwrap(),
                CaptureCounts {
                    firmware: 1,
                    host: 5
                }
            );
            assert_eq!(
                pcap::parse(&bytes).unwrap(),
                [
                    packet(2000, 0),
                    packet(6000, 99),
                    packet(6000, 1),
                    packet(6000, 2),
                    packet(8000, 3),
                    packet(10000, 4)
                ]
            );
            let captured = pcap::parse(&bytes).unwrap();
            assert_eq!(observed.len(), captured.len());
            for (frame, packet) in observed.iter().zip(captured) {
                assert_eq!(frame.ns, packet.ns);
                assert_eq!(frame.data, packet.data);
            }
            assert_eq!(reference.get_or_insert(bytes.clone()), &bytes);
            if !step_mode {
                events = report.applied.to_script().events;
            }
        }
    }
    #[test]
    fn packet_drops_and_pending() {
        for halt in [8, 100] {
            let mut b = board(halt);
            b.plugged = true;
            let mut s = Session::new(Default::default());
            s.set_schedule(
                InputSchedule::new(
                    vec![vec![InputEvent {
                        at: At::Tick(2),
                        action: Action::Ethernet(EthernetInput::Cable(false)),
                    }]],
                    b.hz,
                    &|_| None,
                )
                .unwrap(),
            );
            s.start_packets(
                &b,
                vec![packet(0, 1), packet(2000, 2), packet(20000, 3)],
                2_000_000_000,
            )
            .unwrap();
            s.run_until(&mut b, 8).unwrap();
            let r = s.finish(&mut b).unwrap();
            assert_eq!(r.applied.events.len(), 1);
            assert_eq!(r.warnings.len(), 2);
            assert!(r.warnings[0].contains("2 packet") && r.warnings[0].contains("tick 2"));
            assert!(r.warnings[1].contains("1 of 3"));
        }
    }

    #[test]
    fn scenario_drains_before_host_input() {
        let mut b = board(100);
        b.plugged = true;
        let mut bytes = vec![];
        let mut s = Session::new(Default::default());
        s.start_capture(&mut b, &mut bytes).unwrap();
        b.tick = 6;
        b.frames.push(frame(4));
        s.push_scenario_input(&mut b, Action::Ethernet(EthernetInput::Frame(vec![1; 14])))
            .unwrap();
        s.finish(&mut b).unwrap();
        assert_eq!(
            pcap::parse(&bytes).unwrap(),
            [packet(4000, 99), packet(6000, 1)]
        );
    }
    #[test]
    fn interrupt_stops_at_the_next_boundary() {
        for step_mode in [false, true] {
            let mut b = board(u64::MAX);
            let mut s = Session::new(SessionOptions { step_mode });
            let flag = Arc::new(AtomicBool::new(true));
            s.set_interrupt(flag.clone());
            s.run_until(&mut b, 10).unwrap();
            assert_eq!(b.tick, 0);
            flag.store(false, Ordering::Relaxed);
            b.interrupt = Some(flag);
            s.run_until(&mut b, 300_000_000).unwrap();
            assert!(s.interrupted());
            assert_eq!(b.tick, if step_mode { 2 } else { 100_000_002 });
            s.finish(&mut b).unwrap();
        }
    }
    #[test]
    fn uncaptured_cable_bounds_chunks() {
        let mut b = board(u64::MAX);
        b.plugged = true;
        b.frames.push(frame(2));
        let mut s = Session::new(Default::default());
        // The board overshoots each limit by two ticks.
        s.run_until(&mut b, 200_000_000).unwrap();
        assert_eq!((b.frames.len(), &b.calls[..]), (1, &[200_000_000][..]));
        s.discard_uncaptured_frames();
        s.run_until(&mut b, 400_000_000).unwrap();
        assert!(b.frames.is_empty());
        assert_eq!(b.calls, [200_000_000, 300_000_002, 400_000_000]);
    }
    #[test]
    fn capture_flush_error() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
                Ok(data.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::Error::other("flush failed"))
            }
        }
        let mut b = board(100);
        let mut s = Session::new(Default::default());
        s.start_capture(&mut b, Broken).unwrap();
        assert_eq!(s.finish(&mut b).err().unwrap(), "flush failed");
    }
    #[test]
    fn deferred_reset_replans_packets() {
        let mut b = board(100);
        b.hz = 2_000_000;
        b.plugged = true;
        let mut s = Session::new(Default::default());
        s.set_schedule(
            InputSchedule::new(
                vec![vec![InputEvent {
                    at: At::Tick(2),
                    action: Action::Reset,
                }]],
                b.hz,
                &|_| None,
            )
            .unwrap(),
        );
        s.start_packets(&b, vec![packet(0, 1), packet(2000, 2)], 1_000_000_000)
            .unwrap();
        s.step_boundary(&mut b).unwrap();
        assert!(b.pushed.is_empty());
        s.apply_due_now(&mut b).unwrap();
        assert_eq!(s.next_stop(), Some(4));
        s.run_until(&mut b, 10).unwrap();
        assert_eq!(b.pushed, [(2, 1), (4, 2)]);
    }
    #[test]
    fn slower_clock_before_due_time() {
        let mut b = board(100);
        b.tick = 18;
        b.variable = true;
        b.plugged = true;
        b.hz = 2_000_000;
        let mut s = Session::new(Default::default());
        s.start_packets(&b, vec![packet(0, 1)], 4_000_000_000)
            .unwrap();
        s.run_until(&mut b, 30).unwrap();
        assert_eq!(b.pushed, [(24, 1)]);
    }
    #[test]
    fn idle_steps_do_not_poll_port() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions { step_mode: true });
        s.run_until(&mut b, 80).unwrap();
        assert_eq!(b.polls, 0);
    }
    #[test]
    fn timed_gpio_and_replay() {
        for step_mode in [false, true] {
            for stops in [true, false] {
                let gpio = |at| InputEvent {
                    at,
                    action: Action::Gpio {
                        pin: PinRef::Number(0),
                        level: Level::High,
                    },
                };
                let mut sources = vec![
                    vec![gpio(At::Fs(16_000_000_000)), gpio(At::Fs(20_000_000_000))],
                    vec![gpio(At::Tick(if stops { 18 } else { 16 }))],
                ];
                for replay in [false, true] {
                    let mut b = board(100);
                    b.tick = 10;
                    b.variable = true;
                    b.stops = stops;
                    let mut s = Session::new(SessionOptions { step_mode });
                    s.set_schedule(InputSchedule::new(sources, b.hz, &|_| None).unwrap());
                    s.run_until(&mut b, 32).unwrap();
                    let log = s.finish(&mut b).unwrap().applied;
                    assert_eq!(b.polls, 0);
                    assert_eq!(
                        log.entries
                            .iter()
                            .map(|e| e.applied_tick)
                            .collect::<Vec<_>>(),
                        if stops { [18, 18, 24] } else { [16, 16, 20] }
                    );
                    if !replay {
                        assert_eq!(
                            log.entries.iter().map(|e| e.source).collect::<Vec<_>>(),
                            [0, 1, 0]
                        );
                    }
                    sources = vec![log.to_script().events];
                }
            }
        }
    }
    #[test]
    fn late_capture_keeps_schedule_clock_and_uses_its_own_origin() {
        for stops in [true, false] {
            let mut b = board(100);
            b.variable = true;
            b.stops = stops;
            b.plugged = true;
            let mut bytes = vec![];
            let mut s = Session::new(Default::default());
            let event = InputEvent {
                at: At::Fs(16_000_000_000),
                action: Action::Ethernet(EthernetInput::Frame(vec![1; 14])),
            };
            s.set_schedule(InputSchedule::new(vec![vec![event]], b.hz, &|_| None).unwrap());
            s.run_until(&mut b, 14).unwrap();
            s.start_capture(&mut b, &mut bytes).unwrap();
            let due = if stops { 18 } else { 16 };
            assert_eq!(s.next_stop(), Some(due));
            s.run_until(&mut b, 20).unwrap();
            s.finish(&mut b).unwrap();
            assert_eq!(b.pushed, [(due, 1)]);
            let packets = pcap::parse(&bytes).unwrap();
            assert_eq!(
                packets.iter().find(|p| p.data[0] == 1).unwrap().ns,
                if stops { 2000 } else { 1000 }
            );
        }
    }
    fn uart(port: u8, bytes: &[u8]) -> Action {
        Action::Uart {
            port,
            bytes: bytes.to_vec(),
            baud: None,
        }
    }

    #[test]
    fn host_pending_is_per_port_and_source() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        s.push_host_input(&mut b, uart(0, b"abc")).unwrap();
        assert!(s.uart_input_pending(0, HOST_SOURCE));
        assert!(!s.uart_input_pending(1, HOST_SOURCE));
        s.push_scenario_input(&mut b, uart(1, b"xy")).unwrap();
        assert!(s.uart_input_pending(1, SCENARIO_SOURCE));
        assert!(!s.uart_input_pending(1, HOST_SOURCE));
        assert_eq!(
            crate::record::replay::source_label(HOST_SOURCE, 1),
            "host input 2"
        );
    }

    #[test]
    fn host_slices_replay_full_wire_in_order() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions { step_mode: true });
        for (tick, bytes) in [(10, b"abc"), (20, b"def"), (30, b"ghi")] {
            s.push_host_input(&mut b, uart(0, bytes)).unwrap();
            s.run_until(&mut b, tick).unwrap();
            assert!(!s.uart_input_pending(0, HOST_SOURCE));
        }
        assert_eq!(b.rx.iter().map(|e| e.2).collect::<Vec<_>>(), b"abcdefghi");
        let mut replay = Session::new(SessionOptions { step_mode: true });
        replay.set_schedule(
            InputSchedule::new(vec![s.applied_log().to_script().events], b.hz, &|_| None).unwrap(),
        );
        let mut other = board(100);
        replay.run_until(&mut other, 30).unwrap();
        assert_eq!(other.rx, b.rx);
    }

    #[test]
    fn scenario_bus_requests_replay_at_original_tick() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions { step_mode: true });
        s.run_until(&mut b, 7).unwrap();
        let request = crate::board_io::I2cTransfer {
            bus: 0,
            address: 80,
            write: vec![8],
            read: 2,
            restart: true,
            hz: 100000,
        };
        let spi = crate::board_io::SpiTransfer {
            bus: 1,
            hz: 1_000_000,
            words: vec![0x1234],
        };
        s.push_scenario_input(&mut b, Action::Spi(spi.clone()))
            .unwrap();
        s.push_scenario_input(&mut b, Action::I2c(request.clone()))
            .unwrap();
        s.run_until(&mut b, 10).unwrap();
        let mut replay = Session::new(SessionOptions { step_mode: true });
        replay.set_schedule(
            InputSchedule::new(vec![s.applied_log().to_script().events], b.hz, &|_| None).unwrap(),
        );
        let mut other = board(100);
        replay.run_until(&mut other, 10).unwrap();
        assert_eq!(other.i2c, [(8, request)]);
        assert_eq!(other.spi, [(8, spi)]);
    }
    struct Fake {
        spi: Vec<(u64, crate::board_io::SpiTransfer)>,
        i2c: Vec<(u64, crate::board_io::I2cTransfer)>,
        rx: Vec<(u64, u8, u8)>,
        stops: bool,
        polls: usize,
        variable: bool,
        plugged: bool,
        frames: Vec<EthernetFrame>,
        lost: Option<LostFrames>,
        losing: bool,
        pushed: Vec<(u64, u8)>,
        hz: u64,
        tick: u64,
        resets: Vec<u64>,
        drive: GpioDrive,
        interrupt: Option<Arc<AtomicBool>>,
        calls: Vec<u64>,
        halt: u64,
        samples: Cell<usize>,
        tx: Vec<u8>,
    }
    impl BoardInput for Fake {
        fn push_uart_rx(&mut self, _: u8, _: u8) {}
        fn push_uart_rx_paced(&mut self, port: u8, byte: u8) -> crate::board::UartRxAccept {
            use crate::board::UartRxAccept;
            if self
                .rx
                .iter()
                .any(|&(tick, p, _)| tick == self.tick && p == port)
            {
                return UartRxAccept::QueueFull {
                    retry_tick: self.tick + 1,
                };
            }
            self.rx.push((self.tick, port, byte));
            UartRxAccept::Accepted { due_tick: None }
        }

        fn spi_transfer(&mut self, x: crate::board_io::SpiTransfer) -> Result<(), InputError> {
            self.spi.push((self.tick, x));
            Ok(())
        }
        fn i2c_transfer(&mut self, x: crate::board_io::I2cTransfer) -> Result<(), InputError> {
            self.i2c.push((self.tick, x));
            Ok(())
        }
        fn ethernet(&mut self) -> Option<&mut dyn EthernetHost> {
            self.polls += 1;
            Some(self)
        }
        fn input_capabilities(&self) -> InputCapabilities {
            InputCapabilities {
                ethernet: true,
                gpio_drive_mask: 1,
                gpio_drive_upper: 0,
                paced_uart_ports: 3,
                reset: true,
                ..Default::default()
            }
        }
        fn drive_gpio(&mut self, _: u8, level: Option<bool>) -> Result<(), InputError> {
            self.drive.drive = u64::from(level.is_some());
            self.drive.level = u64::from(level == Some(true));
            Ok(())
        }
        fn reset(&mut self) -> Result<(), InputError> {
            self.resets.push(self.tick);
            self.hz = 1_000_000;
            Ok(())
        }
    }
    impl BoardSignals for Fake {
        fn drain_uart_tx(&mut self, _: u8) -> Vec<u8> {
            std::mem::take(&mut self.tx)
        }
        fn led_states(&self) -> LedStates {
            unimplemented!()
        }
        fn gpio_output_state(&self) -> GpioSnapshot {
            GpioSnapshot {
                output: 0,
                output_enable: 0,
                pin_count: 1,
            }
        }

        fn external_gpio_drive(&self) -> GpioDrive {
            self.samples.set(self.samples.get() + 1);
            self.drive
        }
    }

    impl crate::board::BoardDebug for Fake {
        fn cpu_registers(&self) -> Box<dyn Registers> {
            unimplemented!()
        }
        fn read_memory(&self, _: u64, _: crate::assert_dsl::MemWidth) -> Option<u64> {
            None
        }
    }
    impl Board for Fake {
        fn load_elf(&mut self, _: &[u8]) -> Result<LoadResult, String> {
            unimplemented!()
        }
        fn step_one(&mut self) -> bool {
            if self.is_halted() {
                false
            } else {
                if let Some(flag) = &self.interrupt {
                    flag.store(true, Ordering::Relaxed);
                }
                self.tick += if self.tick.is_multiple_of(2) { 2 } else { 3 };
                if self.variable {
                    match self.tick {
                        14 => self.hz = 2_000_000,
                        18 => self.frames.push(frame(18)),
                        22 => self.hz = 1_000_000,
                        _ => {}
                    }
                }
                true
            }
        }
        fn stops_at_clock_changes(&self) -> bool {
            self.stops
        }
        fn run_until_clock_change(&mut self, limit: Tick) {
            if !self.stops {
                return self.run_until(limit);
            }
            let hz = self.hz;
            while self.tick < limit.0 && hz == self.hz && self.step_one() {}
        }
        fn step_one_observed(
            &mut self,
            obs: &mut dyn crate::exec_observe::ExecObserver,
        ) -> Result<bool, String> {
            let pc = self.tick as u32 * 2;
            let tick = self.tick;
            let progress = self.step_one();
            if progress {
                obs.retired(0, pc, tick, 1);
            }
            Ok(progress)
        }
        fn run_until(&mut self, limit: Tick) {
            if self.variable {
                while self.tick < limit.0 && self.step_one() {}
                return;
            }
            if let Some(flag) = &self.interrupt {
                flag.store(true, Ordering::Relaxed);
            }
            self.calls.push(limit.0);
            if !self.is_halted() {
                self.tick = limit.0 + 2;
            }
        }
        fn is_halted(&self) -> bool {
            self.tick >= self.halt
        }
        fn halt_reason(&self) -> Option<&str> {
            None
        }
        fn current_tick(&self) -> Tick {
            Tick(self.tick)
        }
        fn sys_clk_hz(&self) -> u64 {
            self.hz
        }

        fn debug_summary(&self) -> String {
            String::new()
        }
    }
    fn board(halt: u64) -> Fake {
        Fake {
            rx: vec![],
            stops: true,
            polls: 0,
            variable: false,
            plugged: false,
            frames: vec![],
            lost: None,
            losing: false,
            pushed: vec![],
            hz: 1_000_000,
            tick: 0,
            resets: Vec::new(),
            drive: GpioDrive::default(),
            interrupt: None,
            calls: Vec::new(),
            halt,
            samples: Cell::new(0),
            tx: Vec::new(),
            spi: vec![],
            i2c: vec![],
        }
    }
    #[test]
    fn step_applies_tick_zero_before_first_instruction() {
        let mut b = board(100);
        let mut session = Session::new(SessionOptions { step_mode: true });
        session.set_schedule(schedule());
        assert_eq!(b.drive.drive, 0);
        session.step(&mut b).unwrap();
        assert_eq!(b.drive.drive, 1);
        assert_eq!(session.applied.entries[0].applied_tick, 0);
    }
    #[test]
    fn same_tick_events_from_distinct_sources_both_apply_in_order() {
        let events = [Level::High, Level::Low].map(|level| {
            vec![InputEvent {
                at: At::Tick(0),
                action: Action::Gpio {
                    pin: PinRef::Number(0),
                    level,
                },
            }]
        });
        let mut b = board(100);
        let mut session = Session::new(SessionOptions { step_mode: true });
        session.set_schedule(InputSchedule::new(events.to_vec(), 1_000_000, &|_| None).unwrap());
        session.step(&mut b).unwrap();
        assert_eq!(
            session
                .applied
                .entries
                .iter()
                .map(|e| e.source)
                .collect::<Vec<_>>(),
            vec![0, 1]
        );
        assert_eq!(b.drive.level, 0);
    }
    fn schedule() -> InputSchedule {
        InputSchedule::new(
            vec![vec![
                InputEvent {
                    at: At::Tick(0),
                    action: Action::Gpio {
                        pin: PinRef::Number(0),
                        level: Level::High,
                    },
                },
                InputEvent {
                    at: At::Tick(5),
                    action: Action::Gpio {
                        pin: PinRef::Number(0),
                        level: Level::Release,
                    },
                },
            ]],
            1_000_000,
            &|_| None,
        )
        .unwrap()
    }
    #[test]
    fn apply_due_now_precedes_baseline_and_scenario_source() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        s.set_schedule(schedule());
        s.apply_due_now(&mut b).unwrap();
        assert_eq!(b.drive.level, 1);
        let index = s
            .push_scenario_input(
                &mut b,
                Action::Gpio {
                    pin: PinRef::Number(0),
                    level: Level::Low,
                },
            )
            .unwrap();
        assert_eq!(index, 0);
        assert_eq!(b.drive.level, 0);
        assert_eq!(
            s.applied_log()
                .entries
                .iter()
                .map(|e| e.source)
                .collect::<Vec<_>>(),
            vec![0, SCENARIO_SOURCE]
        );
        assert_eq!(s.applied_log().entries[1].index, 0);
    }
    #[test]
    fn uart_tee_is_non_destructive() {
        let mut b = board(100);
        b.tx = b"ok\n".to_vec();
        let mut s = Session::new(SessionOptions::default());
        s.step_boundary(&mut b).unwrap();
        assert_eq!(s.uart_tx(0), b"ok\n");
        assert_eq!(s.uart_tx(0), b"ok\n");
        assert_eq!(s.finish(&mut b).unwrap().uart_tx[0], b"ok\n");
    }
    #[test]
    fn observed_step_preserves_uart_and_recording() {
        let mut plain_board = board(100);
        let mut seen_board = board(100);
        plain_board.tx = b"ok\n".to_vec();
        seen_board.tx = b"ok\n".to_vec();
        let mut plain_vcd = Vec::new();
        let mut seen_vcd = Vec::new();
        let mut plain = Session::new(SessionOptions { step_mode: true });
        let mut seen = Session::new(SessionOptions { step_mode: true });
        plain
            .start_recording(&mut plain_board, &mut plain_vcd, vec![SignalKind::In(0)])
            .unwrap();
        seen.start_recording(&mut seen_board, &mut seen_vcd, vec![SignalKind::In(0)])
            .unwrap();
        assert!(plain.step(&mut plain_board).unwrap());
        let mut obs = crate::exec_observe::RecordingObserver::default();
        assert!(seen.step_observed(&mut seen_board, &mut obs).unwrap());
        assert_eq!(plain.uart_tx(0), seen.uart_tx(0));
        assert_eq!(plain_board.tick, seen_board.tick);
        assert_eq!(
            plain.finish(&mut plain_board).unwrap().uart_tx[0],
            seen.finish(&mut seen_board).unwrap().uart_tx[0]
        );
        assert_eq!(plain_vcd, seen_vcd);
        assert_eq!(obs.events.len(), 1);
    }
    #[test]
    fn observed_step_reports_scheduled_board_reset_before_stepping() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions { step_mode: true });
        s.set_schedule(
            InputSchedule::new(
                vec![vec![InputEvent {
                    at: At::Tick(1),
                    action: Action::Reset,
                }]],
                1_000_000,
                &|_| None,
            )
            .unwrap(),
        );
        let mut obs = crate::exec_observe::RecordingObserver::default();
        for _ in 0..3 {
            assert!(s.step_observed(&mut b, &mut obs).unwrap());
        }
        use crate::exec_observe::ExecEvent;
        let resets: Vec<_> = obs
            .events
            .iter()
            .filter(|e| matches!(e, ExecEvent::BoardReset { .. }))
            .collect();
        assert_eq!(b.resets.len(), 1);
        assert_eq!(resets, [&ExecEvent::BoardReset { tick: b.resets[0] }]);
        let reset_at = obs
            .events
            .iter()
            .position(|e| matches!(e, ExecEvent::BoardReset { .. }))
            .unwrap();
        assert!(
            obs.events[..reset_at]
                .iter()
                .all(|e| matches!(e, ExecEvent::Retired { tick: 0, .. }))
        );
    }
    #[test]
    fn reset_applies_at_boundary_without_rewinding_uart_tee() {
        let mut b = board(100);
        let mut vcd = Vec::new();
        let mut s = Session::new(SessionOptions { step_mode: true });
        s.set_duration(&b, 4_000_000_000_000);
        s.set_schedule(
            InputSchedule::new(
                vec![vec![InputEvent {
                    at: At::Tick(2),
                    action: Action::Reset,
                }]],
                1_000_000,
                &|_| None,
            )
            .unwrap(),
        );
        s.start_recording(&mut b, &mut vcd, vec![SignalKind::In(0)])
            .unwrap();
        b.tx = b"before".to_vec();
        s.step_boundary(&mut b).unwrap();
        assert_eq!(b.tick, 2);
        assert!(b.resets.is_empty());
        b.tx = b"after".to_vec();
        s.step_boundary(&mut b).unwrap();
        assert_eq!(b.resets, vec![2]);
        assert_eq!(s.deadline(), 4);
        assert_eq!(s.uart_tx(0), b"beforeafter");
        assert_eq!(s.applied_log().entries[0].applied_tick, 2);
        let report = s.finish(&mut b).unwrap();
        assert_eq!(report.uart_tx[0], b"beforeafter");
        assert_eq!(b.samples.get(), 5);
        assert!(
            std::str::from_utf8(&vcd)
                .unwrap()
                .contains("$enddefinitions")
        );
    }
    #[test]
    fn step_boundary_leaves_new_tick_inputs_for_observer() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        s.set_schedule(
            InputSchedule::new(
                vec![vec![InputEvent {
                    at: At::Tick(2),
                    action: Action::Gpio {
                        pin: PinRef::Number(0),
                        level: Level::High,
                    },
                }]],
                1_000_000,
                &|_| None,
            )
            .unwrap(),
        );
        s.step_boundary(&mut b).unwrap();
        assert_eq!(b.tick, 2);
        assert_eq!(b.drive.level, 0);
        s.apply_due_now(&mut b).unwrap();
        assert_eq!(b.drive.level, 1);
    }
    #[test]
    fn scenario_uart_attempt_exposes_delivery() {
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        let index = s
            .push_scenario_input(
                &mut b,
                Action::Uart {
                    port: 0,
                    bytes: b"a".to_vec(),
                    baud: None,
                },
            )
            .unwrap();
        let entry = s
            .applied_log()
            .entries
            .iter()
            .find(|e| e.source == SCENARIO_SOURCE && e.index == index)
            .unwrap();
        assert_eq!(entry.delivered, vec![(b'a', None)]);
    }
    #[test]
    fn fast_boundaries_and_halt_remainder() {
        let mut b = board(8);
        let mut s = Session::new(SessionOptions::default());
        s.set_schedule(schedule());
        s.run_until(&mut b, 20).unwrap();
        let report = s.finish(&mut b).unwrap();
        assert_eq!(b.calls, vec![5, 20]);
        assert_eq!(
            report
                .applied
                .entries
                .iter()
                .map(|e| e.applied_tick)
                .collect::<Vec<_>>(),
            vec![0, 7]
        );
        assert_eq!(report.remaining, 0);
    }
    #[test]
    fn halt_leaves_future_events_pending() {
        let mut b = board(5);
        let mut s = Session::new(SessionOptions::default());
        s.set_schedule(schedule());
        s.run_until(&mut b, 20).unwrap();
        let report = s.finish(&mut b).unwrap();
        assert_eq!(report.remaining, 1);
        assert!(report.warnings.iter().any(|w| w.contains("1 input event")));
    }
    #[test]
    fn tick_zero_is_dumpvars_and_replay_matches() {
        let mut vcd = Vec::new();
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        s.set_schedule(schedule());
        s.start_recording(
            &mut b,
            &mut vcd,
            vec![crate::record::signal::SignalKind::In(0)],
        )
        .unwrap();
        s.run_until(&mut b, 10).unwrap();
        let report = s.finish(&mut b).unwrap();
        assert!(String::from_utf8_lossy(&vcd).contains("$dumpvars\n1!"));
        assert_eq!(
            report
                .applied
                .entries
                .iter()
                .map(|e| e.applied_tick)
                .collect::<Vec<_>>(),
            vec![0, 6]
        );
        let mut vcd2 = Vec::new();
        let mut replay = Session::new(SessionOptions::default());
        replay.set_schedule(
            InputSchedule::new(vec![report.applied.to_script().events], 1_000_000, &|_| {
                None
            })
            .unwrap(),
        );
        let mut b2 = board(100);
        replay
            .start_recording(
                &mut b2,
                &mut vcd2,
                vec![crate::record::signal::SignalKind::In(0)],
            )
            .unwrap();
        replay.run_until(&mut b2, 10).unwrap();
        let r2 = replay.finish(&mut b2).unwrap();
        assert_eq!(
            report
                .applied
                .entries
                .iter()
                .map(|e| e.applied_tick)
                .collect::<Vec<_>>(),
            r2.applied
                .entries
                .iter()
                .map(|e| e.applied_tick)
                .collect::<Vec<_>>()
        );
        assert_eq!(vcd, vcd2);
    }
    #[test]
    fn recording_tracks_clock_changes_without_signal_edges() {
        let mut vcd = Vec::new();
        let mut b = board(100);
        let mut s = Session::new(SessionOptions::default());
        s.start_recording(&mut b, &mut vcd, vec![SignalKind::In(0)])
            .unwrap();
        for (tick, hz) in [(1, 3_000_000), (4, 6_000_000), (10, 6_000_000)] {
            b.tick = tick;
            b.hz = hz;
            s.record_sample(&b).unwrap();
        }
        let report = s.finish(&mut b).unwrap();
        assert!(vcd.ends_with(b"#3\n"));
        assert_eq!(
            report
                .warnings
                .iter()
                .filter(|w| w.contains("quantised"))
                .count(),
            1
        );
    }

    #[test]
    fn initial_boundary_is_sampled_once() {
        let mut vcd = Vec::new();
        let mut b = board(100);
        let mut session = Session::new(SessionOptions::default());
        session
            .start_recording(&mut b, &mut vcd, vec![SignalKind::In(0)])
            .unwrap();
        assert_eq!(b.samples.get(), 1);
        session.step(&mut b).unwrap();
        assert_eq!(b.samples.get(), 2);
    }
    #[test]
    fn recording_samples_once_per_step_without_input() {
        let mut vcd = Vec::new();
        let mut b = board(100);
        let mut session = Session::new(SessionOptions::default());
        session
            .start_recording(&mut b, &mut vcd, vec![SignalKind::In(0)])
            .unwrap();
        for steps in 1..=3 {
            assert!(session.step(&mut b).unwrap());
            assert_eq!(b.samples.get(), 1 + steps);
        }
    }
}
