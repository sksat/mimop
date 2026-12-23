//! Packet replay and capture at the far end of the board's Ethernet cable.
//!
//! A firmware frame is stamped when it has fully arrived and a host frame when
//! it is handed over, so records can be streamed in time order.

use crate::input::{Action, EthernetInput};
use crate::pcap::{Packet, Writer};
use crate::replay::{AppliedLog, ApplyOutcome, ResolvedEvent, apply};
use crate::session::{PACKET_SOURCE, Session};
use crate::time::Timeline;
use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::time::Tick;
use std::io::Write;

// Bound the firmware transcript between drains on an attached cable.
const MAX_CHUNK: u64 = 100_000_000;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CaptureCounts {
    pub firmware: usize,
    pub host: usize,
}
struct Capture<'a> {
    writer: Writer<Box<dyn Write + 'a>>,
    counts: CaptureCounts,
}
#[derive(Default)]
pub(crate) struct Ethernet<'a> {
    timeline: Option<Timeline>,
    capture: Option<Capture<'a>>,
    packets: std::vec::IntoIter<(u128, Vec<u8>)>,
    total: usize,
    dropped: usize,
    first_drop: u64,
    next_poll: u64,
}
impl<'a> Session<'a> {
    /// The first packet's offset is relative to the first capture or replay start.
    pub fn start_packets<B: BoardSystem + BoardInput + ?Sized>(
        &mut self,
        board: &B,
        packets: Vec<Packet>,
        at_fs: u128,
    ) -> Result<(), String> {
        if !board.input_capabilities().ethernet {
            return Err("Ethernet unsupported".into());
        }
        let eth = &mut self.ethernet;
        if eth.total != 0 {
            return Err("packet replay already started".into());
        }
        eth.start(board);
        let first = packets.first().map_or(0, |p| p.ns);
        let mut previous = first;
        eth.total = packets.len();
        eth.packets = packets
            .into_iter()
            .map(|p| {
                previous = previous.max(p.ns);
                (
                    at_fs.saturating_add(u128::from(previous - first) * 1_000_000),
                    p.data,
                )
            })
            .collect::<Vec<_>>()
            .into_iter();
        Ok(())
    }
    pub fn start_capture<B: BoardSystem + BoardInput + ?Sized, W: Write + 'a>(
        &mut self,
        board: &mut B,
        writer: W,
    ) -> Result<(), String> {
        let eth = &mut self.ethernet;
        if eth.capture.is_some() {
            return Err("capture already started".into());
        }
        let host = board.ethernet().ok_or("Ethernet unsupported")?;
        let writer = Writer::new(Box::new(writer) as Box<dyn Write>).map_err(|e| e.to_string())?;
        host.take_frames();
        eth.start(board);
        eth.capture = Some(Capture {
            writer,
            counts: CaptureCounts::default(),
        });
        Ok(())
    }
}
impl Ethernet<'_> {
    fn start<B: BoardSystem + ?Sized>(&mut self, board: &B) {
        self.next_poll = 0;
        self.timeline
            .get_or_insert_with(|| Timeline::new(board.current_tick().0, board.sys_clk_hz()));
    }
    pub fn next(&self) -> Option<u64> {
        let (fs, _) = self.packets.as_slice().first()?;
        Some(self.timeline.as_ref()?.due_tick(*fs))
    }
    pub fn run<B: BoardSystem + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        before: Tick,
        mut stop: u64,
    ) -> Result<(), String> {
        let plugged = board.ethernet().is_some_and(|h| h.cable_plugged());
        if plugged {
            stop = stop.min(before.0.saturating_add(MAX_CHUNK));
        }
        if self.timeline.is_some() {
            board.run_until_clock_change(Tick(stop));
        } else {
            board.run_until(Tick(stop));
        }
        if plugged || self.timeline.is_some() {
            self.drain(board)?;
        } else {
            self.next_poll = 0;
        }
        Ok(())
    }
    pub fn after_step<B: BoardSystem + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        now: u64,
    ) -> Result<(), String> {
        if now >= self.next_poll {
            self.drain(board)?;
        }
        Ok(())
    }
    pub fn drain<B: BoardSystem + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<(), String> {
        let now = board.current_tick().0;
        if let Some(t) = &mut self.timeline {
            t.note(now, board.sys_clk_hz());
        }
        let Some(host) = board.ethernet() else {
            self.next_poll = u64::MAX;
            return Ok(());
        };
        // Direct cable changes outside the schedule are polled at bounded intervals.
        self.next_poll = if self.timeline.is_none() && !host.cable_plugged() {
            now.saturating_add(MAX_CHUNK)
        } else {
            0
        };
        let frames = host.take_frames();
        if let Some(c) = &mut self.capture {
            let timeline = self.timeline.as_ref().unwrap();
            for frame in frames {
                c.writer
                    .packet(timeline.ns_at(frame.end.0), &frame.data)
                    .map_err(|e| e.to_string())?;
                c.counts.firmware += 1;
            }
        }
        Ok(())
    }
    pub fn input<B: BoardSystem + ?Sized>(
        &mut self,
        board: &B,
        now: u64,
        action: &Action,
        result: &ApplyOutcome,
    ) -> Result<(), String> {
        if matches!(action, Action::Ethernet(EthernetInput::Cable(_))) {
            self.next_poll = 0;
        }
        if let Some(t) = &mut self.timeline {
            t.note(now, board.sys_clk_hz());
            if let Some(c) = &mut self.capture
                && let Action::Ethernet(EthernetInput::Frame(data)) = action
                && result.warnings.is_empty()
            {
                c.writer
                    .packet(t.ns_at(now), data)
                    .map_err(|e| e.to_string())?;
                c.counts.host += 1;
            }
        }
        Ok(())
    }
    pub fn deliver<B: BoardSystem + BoardControl + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        now: u64,
        log: &mut AppliedLog,
    ) -> Result<bool, String> {
        let mut delivered = false;
        while self.next().is_some_and(|tick| tick <= now) {
            let index = self.total - self.packets.len();
            let (_, data) = self.packets.next().unwrap();
            let event = ResolvedEvent {
                tick: now,
                seq: 0,
                source: PACKET_SOURCE,
                index,
                action: Action::Ethernet(EthernetInput::Frame(data)),
            };
            let result = apply(board, &event, now).map_err(|e| e.to_string())?;
            if result.warnings.is_empty() {
                self.input(board, now, &event.action, &result)?;
                log.record(&event, now, &result);
                delivered = true;
            } else {
                if self.dropped == 0 {
                    self.first_drop = now;
                }
                self.dropped += 1;
            }
        }
        Ok(delivered)
    }
    pub fn finish(self, warnings: &mut Vec<String>) -> Result<Option<CaptureCounts>, String> {
        if self.dropped > 0 {
            warnings.push(format!(
                "{} packets dropped: cable unplugged, first at tick {}",
                self.dropped, self.first_drop
            ));
        }
        if self.packets.len() > 0 {
            warnings.push(format!(
                "{} of {} packets were not due before the end",
                self.packets.len(),
                self.total
            ));
        }
        if let Some(mut c) = self.capture {
            c.writer.flush().map_err(|e| e.to_string())?;
            Ok(Some(c.counts))
        } else {
            Ok(None)
        }
    }
}
