//! Packet replay and capture at the far end of the board's Ethernet cable.
//!
//! A firmware frame is stamped when it has fully arrived and a host frame when
//! it is handed over, so records can be streamed in time order.

use crate::board::Board;
use crate::board_io::{BoardInput, BoardSignals, InputError};
use crate::ethernet::EthernetHost;
use crate::record::input::{Action, EthernetInput};
use crate::record::pcap::{Packet, Writer};
use crate::record::replay::{AppliedLog, ApplyOutcome, ResolvedEvent, apply};
use crate::record::session::{PACKET_SOURCE, Session};
use crate::record::time::Timeline;
use crate::time::Tick;
use std::borrow::Cow;
use std::io::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameSource {
    Firmware,
    Host,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CableFrame {
    /// Nanoseconds from the shared capture, observation or replay origin.
    pub ns: u64,
    pub source: FrameSource,
    pub data: Vec<u8>,
}

// Bounds the frames the board holds between two drains.
pub(crate) const MAX_CHUNK: u64 = 100_000_000;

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
    origin: Option<u128>,
    capture: Option<Capture<'a>>,
    observed: Option<Vec<CableFrame>>,
    discard: bool,
    pushed: bool,
    packets: std::vec::IntoIter<(u128, Vec<u8>)>,
    total: usize,
    dropped: usize,
    first_drop: u64,
    next_poll: u64,
}
/// Cable observation for hosts that drive the board outside a session.
pub struct FrameTap {
    ethernet: Ethernet<'static>,
    timeline: Timeline,
}

impl FrameTap {
    pub fn new<B: Board + BoardInput + ?Sized>(board: &mut B) -> Option<Self> {
        let mut session = Session::new(Default::default());
        session.observe_frames(board).ok()?;
        session.frame_tap()
    }

    pub fn run<B: Board + BoardInput + ?Sized>(&mut self, board: &mut B, until: Tick) {
        while board.current_tick() < until && !board.is_halted() {
            let before = board.current_tick();
            self.run_segment(board, until);
            if board.current_tick() <= before {
                break;
            }
        }
    }

    /// Run until `until`, or only until the clock changes.
    pub fn run_segment<B: Board + BoardInput + ?Sized>(&mut self, board: &mut B, until: Tick) {
        let before = board.current_tick();
        self.ethernet
            .run(board, before, until.0, Some(&mut self.timeline))
            .expect("tap has no fallible writer");
    }

    pub fn after_step<B: Board + BoardInput + ?Sized>(&mut self, board: &mut B) {
        // Frames carry their own end tick, so they can wait in the board until
        // the segment that converts it ends.
        if board.sys_clk_hz() != self.timeline.hz() {
            self.sync(board);
        }
    }

    /// Call before resuming if the host may have changed the board clock.
    pub fn sync<B: Board + BoardInput + ?Sized>(&mut self, board: &mut B) {
        self.ethernet
            .drain(board, Some(&mut self.timeline))
            .expect("tap has no fallible writer");
    }

    pub fn take<B: Board + BoardInput + ?Sized>(&mut self, board: &mut B) -> Vec<CableFrame> {
        self.sync(board);
        std::mem::take(self.ethernet.observed.as_mut().unwrap())
    }
}

impl<'a> Session<'a> {
    pub fn frame_tap(&self) -> Option<FrameTap> {
        Some(FrameTap {
            ethernet: Ethernet {
                origin: Some(self.ethernet.origin?),
                observed: Some(vec![]),
                ..Default::default()
            },
            timeline: self.timeline.clone()?,
        })
    }

    pub fn observed_frames(&self) -> &[CableFrame] {
        self.ethernet.observed.as_deref().unwrap_or_default()
    }

    /// Drop uncaptured firmware frames, which the board otherwise keeps for
    /// the caller without limit.
    pub fn discard_uncaptured_frames(&mut self) {
        self.ethernet.discard = true;
    }
    /// The first packet's offset is relative to the first capture, observation or replay start.
    pub fn start_packets<B: Board + BoardInput + ?Sized>(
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
        eth.start(board, &mut self.timeline);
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
    pub fn observe_frames<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
    ) -> Result<(), String> {
        let eth = &mut self.ethernet;
        let host = board.ethernet().ok_or("Ethernet unsupported")?;
        eth.receive(host, self.timeline.as_ref())?;
        eth.start(board, &mut self.timeline);
        eth.observed = Some(vec![]);
        Ok(())
    }
    pub fn has_observed_frames(&self) -> bool {
        self.ethernet
            .observed
            .as_ref()
            .is_some_and(|v| !v.is_empty())
    }
    pub fn take_observed_frames(&mut self) -> Vec<CableFrame> {
        self.ethernet
            .observed
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }
    pub fn take_lost_frame_warning(
        &mut self,
        board: &mut (impl BoardInput + ?Sized),
    ) -> Option<String> {
        self.ethernet.take_lost_frame_warning(board)
    }
    pub fn start_capture<B: Board + BoardInput + ?Sized, W: Write + 'a>(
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
        eth.receive(host, self.timeline.as_ref())?;
        eth.start(board, &mut self.timeline);
        eth.capture = Some(Capture {
            writer,
            counts: CaptureCounts::default(),
        });
        Ok(())
    }
}
impl Ethernet<'_> {
    fn start<B: Board + ?Sized>(&mut self, board: &B, timeline: &mut Option<Timeline>) {
        let tick = board.current_tick().0;
        let clock = timeline.get_or_insert_with(|| Timeline::new(tick, board.sys_clk_hz()));
        self.origin.get_or_insert_with(|| clock.time_at(tick));
    }
    pub fn next(&self, timeline: Option<&Timeline>) -> Option<u64> {
        let (fs, _) = self.packets.as_slice().first()?;
        Some(timeline?.due_tick(self.origin?.saturating_add(fs.saturating_mul(1000))))
    }
    pub fn run<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        before: Tick,
        mut stop: u64,
        timeline: Option<&mut Timeline>,
    ) -> Result<(), String> {
        if self.discard || self.active() {
            stop = stop.min(before.0.saturating_add(MAX_CHUNK));
        }
        if timeline.is_some() {
            board.run_until_clock_change(Tick(stop));
        } else {
            board.run_until(Tick(stop));
        }
        self.drain(board, timeline)
    }
    pub fn after_step<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        now: u64,
        timeline: Option<&mut Timeline>,
    ) -> Result<(), String> {
        if self.active() || (self.discard && now >= self.next_poll) {
            self.next_poll = now.saturating_add(MAX_CHUNK);
            self.drain(board, timeline)?;
        } else if let Some(t) = timeline {
            t.note(now, board.sys_clk_hz());
        }
        Ok(())
    }
    pub fn drain<B: Board + BoardInput + ?Sized>(
        &mut self,
        board: &mut B,
        timeline: Option<&mut Timeline>,
    ) -> Result<(), String> {
        // Capture drains no later than the first changed-clock boundary, so
        // all frame ends still belong to the segment about to be retired.
        if (self.discard || self.active())
            && let Some(host) = board.ethernet()
        {
            self.receive(host, timeline.as_deref())?;
        }
        if let Some(t) = timeline {
            t.note(board.current_tick().0, board.sys_clk_hz());
        }
        Ok(())
    }
    fn active(&self) -> bool {
        self.capture.is_some() || self.observed.is_some()
    }
    fn receive(
        &mut self,
        host: &mut dyn EthernetHost,
        timeline: Option<&Timeline>,
    ) -> Result<(), String> {
        let frames = host.take_frames();
        if !frames.is_empty() && self.active() {
            for frame in frames {
                self.record(
                    timeline.unwrap(),
                    frame.end.0,
                    FrameSource::Firmware,
                    Cow::Owned(frame.data),
                )?;
            }
        }
        Ok(())
    }
    fn record(
        &mut self,
        timeline: &Timeline,
        tick: u64,
        source: FrameSource,
        data: Cow<'_, [u8]>,
    ) -> Result<(), String> {
        let ns = stamp(timeline, self.origin.unwrap(), tick);
        if let Some(c) = &mut self.capture {
            c.writer.packet(ns, &data).map_err(|e| e.to_string())?;
            match source {
                FrameSource::Firmware => c.counts.firmware += 1,
                FrameSource::Host => c.counts.host += 1,
            }
        }
        if let Some(queue) = &mut self.observed {
            queue.push(CableFrame {
                ns,
                source,
                data: data.into_owned(),
            });
        }
        Ok(())
    }
    pub fn apply<B: BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        event: &ResolvedEvent,
        now: u64,
    ) -> Result<ApplyOutcome, InputError> {
        if !self.pushed
            && matches!(event.action, Action::Ethernet(EthernetInput::Frame(_)))
            && let Some(host) = board.ethernet()
            && host.cable_plugged()
        {
            // The first push can lose a frame synchronously on a gated MAC.
            host.take_lost_frames();
            self.pushed = true;
        }
        apply(board, event, now)
    }

    pub fn input<B: Board + ?Sized>(
        &mut self,
        board: &B,
        now: u64,
        action: &Action,
        result: &ApplyOutcome,
        timeline: Option<&mut Timeline>,
    ) -> Result<(), String> {
        if let Some(t) = timeline {
            t.note(now, board.sys_clk_hz());
            if self.active()
                && let Action::Ethernet(EthernetInput::Frame(data)) = action
                && result.warnings.is_empty()
            {
                self.record(t, now, FrameSource::Host, Cow::Borrowed(data))?;
            }
        }
        Ok(())
    }
    pub fn deliver<B: Board + BoardInput + BoardSignals + ?Sized>(
        &mut self,
        board: &mut B,
        now: u64,
        log: &mut AppliedLog,
        mut timeline: Option<&mut Timeline>,
    ) -> Result<bool, String> {
        let mut delivered = false;
        while self
            .next(timeline.as_deref())
            .is_some_and(|tick| tick <= now)
        {
            let index = self.total - self.packets.len();
            let (_, data) = self.packets.next().unwrap();
            let event = ResolvedEvent {
                tick: now,
                seq: 0,
                source: PACKET_SOURCE,
                index,
                action: Action::Ethernet(EthernetInput::Frame(data)),
            };
            let result = self.apply(board, &event, now).map_err(|e| e.to_string())?;
            if result.warnings.is_empty() {
                self.input(board, now, &event.action, &result, timeline.as_deref_mut())?;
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
    fn take_lost_frame_warning(&self, board: &mut (impl BoardInput + ?Sized)) -> Option<String> {
        if self.pushed
            && let Some(lost) = board.ethernet().and_then(|host| host.take_lost_frames())
        {
            return Some(format!(
                "{} Ethernet frame(s) sent by the host did not reach the firmware: link not up or MAC stopped, first lost at tick {}",
                lost.count, lost.first.0
            ));
        }
        None
    }
    pub fn finish(
        self,
        board: &mut (impl BoardInput + ?Sized),
        warnings: &mut Vec<String>,
    ) -> Result<Option<CaptureCounts>, String> {
        warnings.extend(self.take_lost_frame_warning(board));
        if self.dropped > 0 {
            warnings.push(format!(
                "{} packet(s) dropped: cable unplugged, first at tick {}",
                self.dropped, self.first_drop
            ));
        }
        if self.packets.len() > 0 {
            warnings.push(format!(
                "{} of {} packet(s) not due before the end",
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

fn stamp(timeline: &Timeline, origin: u128, tick: u64) -> u64 {
    u64::try_from((timeline.time_at(tick) - origin) / 1_000_000_000).unwrap_or(u64::MAX)
}
