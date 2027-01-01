//! FDCAN controllers that share one message RAM and one clock calibration unit.
//! RM0433 chapter 56.
//!
//! Time inside the block counts cycles of the kernel clock `fdcan_ker_ck`. `Clock` converts
//! it to CPU ticks.
mod ccu;
mod cell;
mod rx;
mod tt;
mod tx;

use ccu::Ccu;
use cell::Cell;
use mimop::{Tick, can::*};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
pub use tt::{PULSE_CYCLE, PULSE_MARK, PULSE_TRIGGER};

/// RM0433 §56.4.3. Both controllers address the same 10 KiB.
pub const RAM_WORDS: usize = 2560;

/// The controller on its private wire. Node 1 is the host.
const OWN: Node = 0;
const HOST: Node = 1;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
struct Clock {
    tick: u64,
    cycle: u64,
    /// CPU ticks per kernel cycle, or `None` while the kernel clock is stopped.
    ratio: Option<(u64, u64)>,
}
impl Clock {
    fn cycle(&self, tick: u64) -> u64 {
        let elapsed = tick.saturating_sub(self.tick) as u128;
        self.cycle
            + self
                .ratio
                .map_or(0, |(n, d)| (elapsed * d as u128 / n as u128) as u64)
    }
    /// The first tick at which the kernel clock has reached `cycle`.
    fn tick(&self, cycle: u64) -> Option<u64> {
        let (n, d) = self.ratio?;
        let cycles = cycle.saturating_sub(self.cycle) as u128;
        Some(self.tick + (cycles * n as u128).div_ceil(d as u128) as u64)
    }
    fn set(&mut self, tick: u64, ratio: Option<(u64, u64)>) {
        if self.ratio != ratio {
            *self = Self {
                tick,
                cycle: self.cycle(tick),
                ratio,
            }
        }
    }
}

/// What the SoC around the block provides at one moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Supply {
    /// The bus clock is enabled.
    pub enabled: bool,
    pub reset: bool,
    /// CPU ticks per kernel cycle, or `None` while the kernel clock is stopped.
    pub ratio: Option<(u64, u64)>,
    pub kernel_hz: u64,
    /// One bit for each controller whose RX and TX signals reach pins.
    pub pins: u32,
    /// TIM3_CNT, the external timestamp counter.
    pub stamp: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fdcan {
    #[serde(with = "ram")]
    ram: Box<[u32; RAM_WORDS]>,
    cells: [Cell; 2],
    ccu: Ccu,
    clock: Clock,
    hz: u64,
    now: u64,
    enabled: bool,
    #[serde(skip)]
    cache: std::cell::Cell<Option<Option<Tick>>>,
}
impl Default for Fdcan {
    fn default() -> Self {
        Self {
            ram: Box::new([0; RAM_WORDS]),
            cells: [Cell::time_triggered(), Cell::default()],
            ccu: Ccu::default(),
            clock: Clock::default(),
            hz: 0,
            now: 0,
            enabled: false,
            cache: Default::default(),
        }
    }
}

mod ram {
    use super::RAM_WORDS;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
    /// Most of the RAM stays at zero, so only the words up to the last used one are kept.
    pub fn serialize<S: Serializer>(ram: &[u32; RAM_WORDS], s: S) -> Result<S::Ok, S::Error> {
        let used = ram.iter().rposition(|&w| w != 0).map_or(0, |i| i + 1);
        ram[..used].serialize(s)
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(d: D) -> Result<Box<[u32; RAM_WORDS]>, D::Error> {
        let used = Vec::<u32>::deserialize(d)?;
        let mut ram = Box::new([0; RAM_WORDS]);
        ram.get_mut(..used.len())
            .ok_or_else(|| D::Error::custom("FDCAN message RAM"))?
            .copy_from_slice(&used);
        Ok(ram)
    }
}

impl Fdcan {
    pub fn valid(&self) -> bool {
        self.cells.iter().all(Cell::valid)
            && self.ccu.valid()
            && self.clock.ratio.is_none_or(|(n, d)| n > 0 && d > 0)
    }

    /// Whether the block has a register at this offset. Block 2 is the calibration unit.
    pub fn implemented(block: usize, o: u32) -> bool {
        match block {
            0 => o <= 0xf8 || (0x100..=0x140).contains(&o) || o == 0x300,
            1 => o <= 0xf8,
            _ => o <= 0x14,
        }
    }
    /// Whether a controller takes its time stamps from [`Supply::stamp`].
    pub fn stamps_externally(&self) -> bool {
        self.cells.iter().any(Cell::stamps_externally)
    }
    /// The trigger inputs that the time-triggered part listens to, one bit for each.
    pub fn trigger_inputs(&self) -> u8 {
        self.cells[0]
            .tt
            .as_ref()
            .map_or(0, |tt| tt.trigger_inputs())
    }

    pub fn supply(&mut self, now: u64, s: Supply) {
        self.cache.set(None);
        self.advance(now);
        for (n, c) in self.cells.iter_mut().enumerate() {
            c.pins = s.pins >> n & 1 != 0;
            c.external_stamp = s.stamp;
        }
        self.enabled = s.enabled && !s.reset;
        self.hz = s.kernel_hz;
        self.clock.set(now, s.ratio);
        if s.reset {
            for c in &mut self.cells {
                c.reset()
            }
            self.ccu = Ccu::default();
        }
    }

    /// The cables and the other nodes on them outlive the controllers that `old` describes.
    pub fn inherit(&mut self, old: &mut Self) {
        for (c, old) in self.cells.iter_mut().zip(&mut old.cells) {
            c.external = old.external;
            c.host_ack = old.host_ack;
            c.log = std::mem::take(&mut old.log);
        }
        self.cache.set(None);
    }

    fn advance(&mut self, now: u64) -> u64 {
        self.now = self.now.max(now);
        let cycle = self.clock.cycle(self.now);
        for c in &mut self.cells {
            c.settle(cycle)
        }
        cycle
    }

    /// Registers of controller 0 or 1, or of the clock calibration unit as block 2.
    pub fn access(
        &mut self,
        block: usize,
        o: u32,
        write: Option<u32>,
    ) -> Result<u32, &'static str> {
        self.cache.set(None);
        if !self.enabled {
            return Ok(0);
        }
        let now = self.advance(self.now);
        if block == 2 {
            let open = self.cells[0].configurable();
            let mut value = self.ccu.access(o, write, open)?;
            if o == 12 {
                value |= self.ccu.watchdog(now) << 16;
            }
            self.calibrate(now);
            return Ok(value);
        }
        let Some(c) = self.cells.get_mut(block) else {
            return Err("reserved FDCAN block");
        };
        let value = match write {
            Some(v) => {
                c.write(now, o, v);
                0
            }
            None => c.read(now, o),
        };
        if block == 0 {
            self.calibrate(now);
        }
        self.cells[block].settle(now);
        Ok(value)
    }

    /// Word offsets into the message RAM wrap, because its decoder ignores the upper bits.
    pub fn ram(&mut self, offset: u32, write: Option<(u32, u32)>) -> u32 {
        let word = &mut self.ram[offset as usize / 4 % RAM_WORDS];
        if let Some((value, lanes)) = write {
            *word = *word & !lanes | value & lanes;
        }
        *word
    }

    /// Lines FDCAN1_IT0, FDCAN1_IT1, FDCAN2_IT0, FDCAN2_IT1 and FDCAN_CAL.
    pub fn irqs(&self) -> [bool; 5] {
        if !self.enabled {
            return [false; 5];
        }
        let [[a, b], [c, d]] = self.cells.each_ref().map(Cell::irqs);
        [a, b, c, d, self.ccu.irq()]
    }

    /// Follow the clock calibration unit: it sets the time quantum of both controllers and
    /// keeps them from sending until it is calibrated.
    fn calibrate(&mut self, now: u64) {
        self.ccu.follow(self.cells[0].started());
        for c in &mut self.cells {
            c.set_quantum(now, self.ccu.quantum(), self.ccu.restricted());
        }
    }

    pub fn due(&self) -> Option<Tick> {
        if let Some(d) = self.cache.get() {
            return d;
        }
        let due = self.enabled.then(|| {
            let cycle = self.clock.cycle(self.now);
            let pulses = self.cells[0].tt.as_ref().is_some_and(|tt| tt.pulses != 0);
            self.cells
                .iter()
                .filter_map(|c| c.due(cycle, &self.ram))
                .chain(self.ccu.due())
                .chain(pulses.then_some(cycle))
                .min()
        });
        let due = due
            .flatten()
            .and_then(|cycle| self.clock.tick(cycle))
            .map(|t| Tick(t.max(self.now)));
        self.cache.set(Some(due));
        due
    }

    pub fn service(&mut self, now: u64) {
        self.cache.set(None);
        let limit = self.clock.cycle(now);
        self.now = self.now.max(now);
        if !self.enabled {
            return;
        }
        for n in 0..2 {
            let mut events = vec![];
            self.cells[n].service(limit, &mut self.ram, &mut events);
            if n == 0 {
                for e in events {
                    self.measure(&e);
                }
            }
        }
        if self.ccu.expire(limit) {
            self.calibrate(limit)
        }
    }

    fn measure(&mut self, e: &Event) {
        if self.ccu.event(e, self.cells[0].buffered) {
            self.calibrate(e.end)
        }
    }

    /// Levels of the event trigger and stop watch trigger inputs, one bit for each input.
    pub fn trigger(&mut self, now: u64, events: u8, stops: u8) {
        self.cache.set(None);
        let now = self.advance(now);
        let bus = self.cells[0].bus();
        if let Some(tt) = self.cells[0].tt.as_mut().filter(|_| self.enabled) {
            tt.trigger(now, events, stops, bus)
        }
    }
    /// Pulses of the time-triggered part since the last call.
    pub fn take_pulses(&mut self) -> u8 {
        self.cache.set(None);
        (self.cells[0].tt.as_mut()).map_or(0, |tt| std::mem::take(&mut tt.pulses))
    }

    pub fn fault_next(&mut self, n: usize, f: Fault) {
        self.cells[n].wire.fault_next(f)
    }

    /// Send the bit after FDF of the next CAN FD frame recessive.
    pub fn reserve_next(&mut self, n: usize) {
        self.cells[n].wire.reserve_next()
    }

    pub fn monitor(&mut self, n: usize) -> Option<Event> {
        self.cells[n].log.pop_front()
    }
}

impl CanHost for Fdcan {
    fn connect(&mut self, n: usize) -> Result<(), &'static str> {
        let c = self.cells.get_mut(n).ok_or("unknown CAN controller")?;
        if c.external || c.wire.next_event().is_some() {
            return Err("CAN controller already connected or busy");
        }
        self.cache.set(None);
        c.external = true;
        Ok(())
    }
    fn port(&mut self, n: usize) -> PortState {
        let now = self.advance(self.now);
        let c = &self.cells[n];
        let enabled = self.enabled
            && self.clock.ratio.is_some()
            && c.active()
            && c.pins
            && (!c.loopback() || !c.silent() && c.ready(&self.ram).is_some());
        let request = c
            .ready(&self.ram)
            .filter(|&(_, after)| enabled && now >= after)
            .map(|(order, _)| c.frame(&self.ram, order, now));
        PortState {
            hz: Some(self.hz),
            fd: c.fd(),
            timing: c.timing(),
            enabled,
            silent: c.silent(),
            passive: c.quiet(),
            request,
        }
    }
    fn observe(&mut self, n: usize, id: Node, e: &Event) {
        self.cache.set(None);
        let now = self.advance(self.now);
        if !self.enabled || self.clock.ratio.is_none() {
            return;
        }
        let duration = self.clock.cycle(self.now + (e.end - e.start)) - now;
        let c = &mut self.cells[n];
        if !c.pins {
            return;
        }
        let own = e.transmitters.contains(&id) || e.lost.contains(&id);
        if c.loopback() && !own {
            return;
        }
        let mut e = e.clone();
        if c.loopback() && e.kind == Kind::Error(Fault::Ack) {
            e.kind = Kind::Delivered;
            e.error_after = None;
        }
        c.observe(now, duration, id, &e, &mut self.ram);
        if n == 0 && e.kind != Kind::Start {
            // The calibration unit measures with the kernel clock of this board.
            e.start = now.saturating_sub(duration);
            e.end = now;
            self.measure(&e);
        }
    }
    fn send(&mut self, n: usize, f: CanFrame) -> Result<(), &'static str> {
        let now = self.advance(self.now);
        let c = self.cells.get_mut(n).ok_or("unknown CAN controller")?;
        if c.external || c.loopback() {
            return Err("CAN port connected to another bus or in loopback");
        }
        if !self.enabled || self.clock.ratio.is_none() || !c.pins || !c.timed() {
            return Err("CAN clock or pins disconnected");
        }
        self.cache.set(None);
        c.join_host();
        c.wire.inject(HOST, now, f)
    }
    fn acknowledge(&mut self, n: usize, on: bool) -> Result<(), &'static str> {
        self.cells
            .get_mut(n)
            .ok_or("unknown CAN controller")?
            .host_ack = on;
        Ok(())
    }
    fn take_sent(&mut self, n: usize) -> Option<CanFrame> {
        let log: &mut VecDeque<Event> = &mut self.cells.get_mut(n)?.log;
        while let Some(e) = log.pop_front() {
            if e.kind == Kind::Delivered && e.transmitters.contains(&OWN) {
                return Some(e.frame);
            }
        }
        None
    }
}
