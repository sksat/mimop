//! RM0390 chapter 30. Each controller has its own pins and protocol engine.
//! Only CAN1 decodes the shared filter RAM.
use mimop::{Tick, can::*};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

type Mailbox = [u32; 4];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Filters {
    master: u32,
    list: u32,
    wide: u32,
    fifo: u32,
    active: u32,
    ram: [[u32; 2]; 28],
}
impl Filters {
    fn reset() -> Self {
        Self {
            master: 0x2a1c0e01,
            ..Self::default()
        }
    }
    fn access(&mut self, o: u32, w: Option<u32>, dual: bool) -> Result<u32, &'static str> {
        let mask = if dual { 0xfffffff } else { 0x3fff };
        let init = self.master & 1 != 0;
        let reg = |r: &mut u32, allowed: bool, m: u32| {
            if allowed && let Some(v) = w {
                *r = *r & !m | v & m;
            }
            Ok(*r)
        };
        match o {
            0x200 => {
                if dual && w.is_some_and(|v| v >> 8 & 63 > 28) {
                    return Err("CAN2SB exceeds 28 banks");
                }
                reg(&mut self.master, true, if dual { 0x3f01 } else { 1 })
            }
            0x204 => reg(&mut self.list, init, mask),
            0x20c => reg(&mut self.wide, init, mask),
            0x214 => reg(&mut self.fifo, init, mask),
            0x21c => reg(&mut self.active, true, mask),
            0x240..=0x31c if dual || o < 0x2b0 => {
                let i = ((o - 0x240) / 8) as usize;
                reg(
                    &mut self.ram[i][(o >> 2 & 1) as usize],
                    init || self.active >> i & 1 == 0,
                    !0,
                )
            }
            _ => Err("reserved CAN filter register"),
        }
    }
    fn accept(&self, id: u32, n: usize, dual: bool) -> Option<(usize, u32)> {
        if self.master & 1 != 0 {
            return None;
        }
        let split = (self.master >> 8 & 63) as usize;
        let banks = if !dual {
            0..14
        } else if split == 0 {
            0..28
        } else if n == 0 {
            0..split
        } else {
            split..28
        };
        let short = (id >> 16 & 0xffe0) | (id & 2) << 3 | (id & 4) << 1 | (id >> 18 & 7);
        let mut indices = [0; 2];
        let mut best = None;
        for i in banks {
            let wide = self.wide >> i & 1 != 0;
            let list = self.list >> i & 1 != 0;
            let fifo = (self.fifo >> i & 1) as usize;
            let count = if wide { 1 } else { 2 } * if list { 2 } else { 1 };
            let base = indices[fifo];
            indices[fifo] += count;
            if self.active >> i & 1 == 0 {
                continue;
            }
            let [a, b] = self.ram[i];
            for j in 0..count {
                let word = self.ram[i][if wide || !list {
                    j as usize
                } else {
                    j as usize / 2
                }];
                let hit = match (wide, list) {
                    (true, true) => id == word,
                    (true, false) => (id ^ a) & b == 0,
                    (false, true) => short == word >> (16 * (j % 2)) & 65535,
                    (false, false) => (short ^ word) & (word >> 16) == 0,
                };
                if hit {
                    let key = (!wide, !list, base + j, i, fifo);
                    if best.is_none_or(|k| k > key) {
                        best = Some(key)
                    }
                }
            }
        }
        best.map(|(_, _, index, _, fifo)| (fifo, index))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Cell {
    mcr: u32,
    msr: u32,
    tsr: u32,
    ier: u32,
    btr: u32,
    tec: u32,
    rec: u32,
    lec: u32,
    tx: [Mailbox; 3],
    order: [u64; 3],
    seq: u64,
    current: Option<usize>,
    abort: bool,
    rx: [VecDeque<Mailbox>; 2],
    flags: [u32; 2],
    sync: Option<u64>,
    resume: u64,
    epoch: u64,
    stamp: u32,
    divider: u64,
    enabled: bool,
    pins: bool,
    paused: Option<u64>,
    start: u64,
    levels: Vec<bool>,
    host_ack: bool,
    wire: CanBus,
    external: bool,
    log: VecDeque<Event>,
}
/// The controller on its private wire. Node 1 is the host.
const OWN: Node = 0;
impl Default for Cell {
    fn default() -> Self {
        let mut wire = CanBus::default();
        wire.attach(Timing::new(1), false);
        wire.attach(Timing::new(1), true);
        Self {
            mcr: 0x10002,
            msr: 0xc02,
            tsr: 0,
            ier: 0,
            btr: 0x01230000,
            tec: 0,
            rec: 0,
            lec: 0,
            tx: Default::default(),
            order: [0; 3],
            seq: 0,
            current: None,
            abort: false,
            rx: Default::default(),
            flags: [0; 2],
            sync: None,
            resume: 0,
            epoch: 0,
            stamp: 0,
            divider: 1,
            enabled: false,
            pins: false,
            paused: None,
            start: 0,
            levels: Vec::new(),
            host_ack: false,
            wire,
            external: false,
            log: Default::default(),
        }
    }
}
fn identifier(f: &CanFrame) -> u32 {
    (if f.extended {
        f.id << 3 | 4
    } else {
        f.id << 21
    }) | (f.remote as u32) << 1
}
fn frame(m: Mailbox) -> CanFrame {
    let extended = m[0] & 4 != 0;
    let remote = m[0] & 2 != 0;
    let dlc = (m[1] & 15) as u8;
    let mut data = Vec::new();
    if !remote {
        for i in 0..dlc.min(8) as usize {
            data.push((m[2 + i / 4] >> (8 * (i % 4))) as u8)
        }
    }
    CanFrame {
        id: m[0] >> if extended { 3 } else { 21 },
        extended,
        remote,
        dlc,
        data,
        fd: false,
        esi: false,
        brs: false,
    }
}
impl Cell {
    fn timing(&self) -> Timing {
        let tq = self.divider * ((self.btr & 1023) + 1) as u64;
        let sample = tq * (2 + ((self.btr >> 16) & 15) as u64);
        Timing {
            bit: sample + tq * (1 + ((self.btr >> 20) & 7) as u64),
            sample,
            sjw: tq * (1 + ((self.btr >> 24) & 3) as u64),
            delay: 0,
        }
    }
    fn loopback(&self) -> bool {
        self.btr & 1 << 30 != 0
    }
    fn private_wire(&self) -> bool {
        !self.external || !self.pins || self.loopback() && self.silent()
    }
    fn silent(&self) -> bool {
        self.btr & 1 << 31 != 0
    }
    fn normal(&self) -> bool {
        self.enabled && self.paused.is_none() && self.msr & 3 == 0 && self.tec < 256
    }
    fn pending(&self, i: usize) -> bool {
        self.tx[i][0] & 1 != 0
    }
    fn priority(&self, i: usize) -> (u64, usize) {
        let id = self.tx[i][0];
        let key = if self.mcr & 4 != 0 {
            self.order[i]
        } else if id & 4 != 0 {
            ((id & 0xffe00000) | 3 << 19 | (id >> 2 & 0x7fffe) | (id >> 1 & 1)) as u64
        } else {
            ((id & 0xffe00000) | (id & 2) << 19) as u64
        };
        (key, i)
    }
    fn status(&self) -> u32 {
        let mut v = self.tsr;
        let mut free = None;
        let mut low = None;
        let mut count = 0;
        for i in 0..3 {
            if self.pending(i) {
                count += 1;
                low = low.max(Some(self.priority(i)))
            } else {
                v |= 1 << (26 + i);
                free.get_or_insert(i);
            }
        }
        let i = low.unwrap_or_default().1;
        if count > 1 {
            v |= 1 << (29 + i)
        }
        v | ((free.unwrap_or(i) as u32) << 24)
    }
    fn esr(&self) -> u32 {
        let level = self.tec.max(self.rec);
        self.rec << 24
            | (self.tec & 255) << 16
            | self.lec << 4
            | ((self.tec >= 256) as u32) << 2
            | ((level >= 128) as u32) << 1
            | (level >= 96) as u32
    }
    fn finish(&mut self, i: usize, result: u32) {
        self.tx[i][0] &= !1;
        self.tsr = self.tsr & !(15 << (8 * i)) | ((1 | result) << (8 * i));
    }
    fn mode(&mut self, now: u64) {
        if self.msr & 0x300 != 0 {
            return;
        }
        if self.mcr & 2 != 0 {
            if self.msr & 2 == 0 && self.ier & 0x20000 != 0 {
                self.msr |= 16
            }
            self.msr = self.msr & !1 | 2;
            self.sync = None
        } else if self.mcr & 1 != 0 {
            self.msr = self.msr & !18 | 1;
            self.sync = None
        } else if self.sync.is_none()
            && (self.msr & 3 != 0 || self.tec >= 256 && self.mcr & 64 != 0)
        {
            self.start = now;
            self.sync = Some(now + self.timing().bit * if self.tec >= 256 { 128 * 11 } else { 11 });
        }
    }
    fn access(&mut self, now: u64, o: u32, w: Option<u32>) -> Result<u32, &'static str> {
        let v = w.unwrap_or_default();
        match o {
            0 => {
                if w.is_some() {
                    if (self.mcr ^ v) & 128 != 0 {
                        self.epoch = now
                    }
                    self.mcr = v & 0x100ff;
                    self.mode(now)
                }
                Ok(self.mcr)
            }
            4 => {
                self.msr &= !(v & 28);
                if self.levels.is_empty() {
                    return Ok(self.msr);
                }
                let t = self.timing();
                let elapsed = self.paused.unwrap_or(now).saturating_sub(self.start);
                let level = |i: u64| {
                    u32::from(
                        self.levels
                            .get((i / t.bit) as usize)
                            .copied()
                            .unwrap_or(true),
                    )
                };
                let sample = elapsed.checked_sub(t.sample).map_or(1, level);
                Ok(self.msr & !0xc00 | level(elapsed) << 11 | sample << 10)
            }
            8 => {
                for i in 0..3 {
                    let b = v >> (8 * i);
                    let clear = if b & 1 != 0 { 15 } else { b & 14 };
                    self.tsr &= !(clear << (8 * i));
                    if b & 128 != 0 && self.pending(i) {
                        if self.current == Some(i) {
                            self.abort = true
                        } else {
                            self.finish(i, 0)
                        }
                    }
                }
                Ok(self.status())
            }
            12 | 16 => {
                let i = (o / 4 - 3) as usize;
                self.flags[i] &= !(v & 24);
                if v & 32 != 0 {
                    self.rx[i].pop_front();
                }
                Ok(self.flags[i] | self.rx[i].len() as u32)
            }
            20 => {
                if w.is_some() {
                    self.ier = v & 0x38f7f
                }
                Ok(self.ier)
            }
            24 => {
                if w.is_some() {
                    self.lec = v >> 4 & 7
                }
                Ok(self.esr())
            }
            28 => {
                if w.is_some() && self.msr & 1 != 0 {
                    self.btr = v & 0xc37f03ff
                }
                Ok(self.btr)
            }
            0x180..=0x1ac => {
                let i = ((o - 0x180) / 16) as usize;
                let j = (o / 4 % 4) as usize;
                if w.is_some() && !self.pending(i) {
                    if j == 0 && v & 1 != 0 {
                        if self.tx[i][1] & 15 > 8 {
                            return Err("bxCAN DLC above 8");
                        }
                        self.seq += 1;
                        self.order[i] = self.seq;
                        self.tsr &= !(15 << (8 * i))
                    }
                    self.tx[i][j] = if j == 1 { v & 0xffff010f } else { v };
                }
                Ok(self.tx[i][j])
            }
            0x1b0..=0x1cc => Ok(self.rx[((o - 0x1b0) / 16) as usize]
                .front()
                .map_or(0, |m| m[(o / 4 % 4) as usize])),
            _ => Err("reserved CAN register"),
        }
    }
    fn receive(&mut self, f: &CanFrame, (i, index): (usize, u32)) {
        let q = &mut self.rx[i];
        if q.len() == 3 {
            self.flags[i] |= 16;
            if self.mcr & 8 != 0 {
                return;
            }
            q.pop_back();
        }
        let mut m = [
            identifier(f),
            self.stamp << 16 | index << 8 | f.data.len() as u32,
            0,
            0,
        ];
        for (j, &b) in f.data.iter().enumerate() {
            m[2 + j / 4] |= u32::from(b) << (8 * (j % 4))
        }
        q.push_back(m);
        if q.len() == 3 {
            self.flags[i] |= 8;
        }
    }
    fn stamp(&self, now: u64) -> u32 {
        let t = self.timing();
        if self.mcr & 128 == 0 {
            0
        } else {
            ((now.saturating_sub(self.epoch) + t.sample) / t.bit) as u32 & 65535
        }
    }
    fn next(&self) -> Option<usize> {
        (0..3)
            .filter(|&i| self.pending(i))
            .min_by_key(|&i| self.priority(i))
    }
    fn ready(&self) -> bool {
        self.normal()
            && self.msr & 0x300 == 0
            && (!self.silent() || self.loopback())
            && self.next().is_some()
    }
    fn offer(&self, now: u64) -> CanFrame {
        let mut m = self.tx[self.next().unwrap()];
        if self.mcr & 128 != 0 && m[1] & 0x10f == 0x108 {
            m[3] = m[3] & 65535 | ((self.stamp(now) as u16).swap_bytes() as u32) << 16;
        }
        frame(m)
    }
    fn observe(&mut self, now: u64, node: Node, e: &Event, hit: Option<(usize, u32)>) {
        let tx = e.transmitters.contains(&node);
        let lost = e.lost.contains(&node);
        if e.kind == Kind::Start {
            if self.msr & 2 != 0 {
                self.msr |= 8;
                if self.mcr & 32 != 0 {
                    self.mcr &= !2;
                }
            }
            if self.msr & 3 != 0 || self.tec >= 256 {
                self.mode(now);
                if let Some(deadline) = self.sync {
                    // SOF interrupts a partial sequence but preserves whole groups of eleven.
                    let bit = self.timing().bit;
                    let group = bit * 11;
                    let remaining = deadline.saturating_sub(now).div_ceil(group);
                    let tail = e.levels().iter().rev().take_while(|&&v| v).count() as u64;
                    let duration = e.end - e.start;
                    self.start = now + duration.saturating_sub(tail * bit);
                    self.sync = Some((self.start + remaining * group).max(now + duration));
                }
                return;
            }
            self.start = now;
            self.levels = e.levels();
            self.stamp = self.stamp(now);
            self.msr |= if tx { 256 } else { 512 };
            if tx || lost {
                self.current = self.next();
                if let Some(i) = self.current {
                    if self.mcr & 128 != 0 {
                        self.tx[i][1] = self.tx[i][1] & 65535 | self.stamp << 16
                    }
                    if lost {
                        self.current = None;
                        if self.mcr & 16 != 0 {
                            self.finish(i, 4)
                        }
                    }
                }
            }
            return;
        }
        if self.msr & 0x300 == 0 {
            return;
        }
        self.levels.clear();
        self.msr &= !0x300;
        let before = self.esr();
        let unread = !tx && !e.receivers.contains(&node);
        let kind = match e.kind {
            // A silent controller cannot stop a CAN FD frame, but it cannot read it either.
            Kind::Delivered if unread => Kind::Error(Fault::Form),
            kind => kind,
        };
        match kind {
            Kind::Delivered => {
                self.lec = 0;
                if tx {
                    self.tec = self.tec.saturating_sub(1)
                }
                if (!tx && e.receivers.contains(&node)) || tx && self.loopback() {
                    self.rec = if self.rec > 128 {
                        120
                    } else {
                        self.rec.saturating_sub(1)
                    };
                    if let Some(hit) = hit {
                        self.receive(&e.frame, hit)
                    }
                }
            }
            Kind::Error(f) => {
                self.lec = f as u32;
                if tx {
                    if f != Fault::Ack || before & 2 == 0 {
                        self.tec += 8
                    }
                } else {
                    self.rec = (self.rec + 1).min(255)
                }
                if self.ier & (0x800 | ((self.esr() & !before & 7) << 8)) != 0 {
                    self.msr |= 4
                }
            }
            _ => unreachable!(),
        }
        if let Some(i) = self.current.take() {
            if e.kind == Kind::Delivered {
                self.finish(i, 2)
            } else if self.abort || self.mcr & 16 != 0 {
                self.finish(i, 8)
            }
            self.abort = false;
        }
        self.resume = now + self.timing().bit * if tx && self.esr() & 2 != 0 { 11 } else { 3 };
        self.mode(now)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BxCan {
    cells: Vec<Cell>,
    filters: Filters,
    now: u64,
    #[serde(skip)]
    cache: std::cell::Cell<Option<Option<Tick>>>,
}
impl BxCan {
    pub fn valid(&self, count: usize) -> bool {
        self.cells.len() == count
            && self.filters.master >> 8 & 63 <= 28
            && self.cells.iter().all(|c| {
                c.wire.valid(2)
                    && c.current.is_none_or(|i| i < 3 && c.pending(i))
                    && c.rx.iter().all(|q| q.len() <= 3)
                    && c.log.len() <= 256
                    && c.levels.len() <= MAX_BITS as usize
                    && (1..=16).contains(&c.divider)
                    && c.tec <= 263
                    && c.rec <= 255
                    && (0..3).all(|i| !c.pending(i) || c.tx[i][1] & 15 <= 8)
            })
    }
    pub fn new(count: usize) -> Self {
        Self {
            cells: vec![Cell::default(); count],
            filters: Filters::reset(),
            now: 0,
            cache: Default::default(),
        }
    }
    fn reset(&mut self, n: usize) {
        if n == 0 {
            self.filters = Filters::reset();
        }
        let c = &mut self.cells[n];
        *c = Cell {
            enabled: c.enabled,
            pins: c.pins,
            divider: c.divider,
            external: c.external,
            host_ack: c.host_ack,
            log: std::mem::take(&mut c.log),
            ..Cell::default()
        }
    }
    /// The cable and the other nodes on it outlive the controller that `old` describes.
    pub fn inherit(&mut self, old: &mut Self) {
        for (c, old) in self.cells.iter_mut().zip(&mut old.cells) {
            c.external = old.external;
            c.host_ack = old.host_ack;
            c.log = std::mem::take(&mut old.log);
        }
        self.cache.set(None);
    }
    /// Enable and reset masks are relative to CAN1EN.
    pub fn clock(
        &mut self,
        now: u64,
        en: u32,
        rst: u32,
        divider: u64,
        pins: u32,
        stop: u32,
        debug: bool,
    ) {
        self.cache.set(None);
        self.now = now;
        for n in 0..self.cells.len() {
            if rst >> n & 1 != 0 {
                self.reset(n)
            }
            let c = &mut self.cells[n];
            c.enabled = en & !rst & (1 << n | 1) == (1 << n | 1);
            c.divider = divider.max(1);
            c.pins = pins >> n & 1 != 0;
            if !c.enabled || debug && (stop >> n & 1 != 0 || c.mcr & 65536 != 0) {
                c.paused.get_or_insert(now);
            } else if let Some(t) = c.paused.take() {
                let delta = now.saturating_sub(t);
                c.start += delta;
                c.epoch += delta;
                c.resume += delta;
                if let Some(d) = &mut c.sync {
                    *d += delta
                }
                c.wire.shift(delta);
            }
        }
    }
    pub fn access(&mut self, n: usize, o: u32, w: Option<u32>) -> Result<u32, &'static str> {
        self.cache.set(None);
        if o & 3 != 0 {
            return Err("unaligned CAN register");
        }
        if !self.cells[n].enabled {
            return Ok(0);
        }
        if n == 0 && o >= 0x200 {
            return self.filters.access(o, w, self.cells.len() == 2);
        }
        if o == 0 && w.is_some_and(|v| v & 32768 != 0) {
            self.reset(n);
            return Ok(0);
        }
        self.cells[n].access(self.now, o, w)
    }
    pub fn irqs(&self, n: usize) -> [bool; 4] {
        let c = &self.cells[n];
        if !c.enabled {
            return [false; 4];
        }
        let rx = |i: usize| {
            let m = c.ier >> (1 + 3 * i);
            m & 1 != 0 && !c.rx[i].is_empty() || m << 2 & c.flags[i] != 0
        };
        [
            c.ier & 1 != 0 && c.tsr & 0x10101 != 0,
            rx(0),
            rx(1),
            c.msr & ((c.ier >> 13) & 28) != 0,
        ]
    }
    pub fn due(&self) -> Option<Tick> {
        if let Some(d) = self.cache.get() {
            return d;
        }
        let d = self
            .cells
            .iter()
            .filter(|c| c.enabled && c.paused.is_none())
            .flat_map(|c| {
                let send = c.private_wire() && c.ready();
                [
                    c.sync,
                    c.wire.next_event(),
                    send.then_some(c.resume.max(self.now).max(c.wire.idle_at())),
                ]
            })
            .flatten()
            .min()
            .map(Tick);
        self.cache.set(Some(d));
        d
    }
    pub fn service(&mut self, now: u64) {
        self.cache.set(None);
        self.now = now;
        for n in 0..self.cells.len() {
            let c = &mut self.cells[n];
            if !c.enabled || c.paused.is_some() {
                continue;
            }
            if c.sync == Some(now) {
                c.sync = None;
                c.msr &= !19;
                if c.tec >= 256 {
                    c.tec = 0;
                    c.rec = 0;
                    c.lec = 0
                }
            }
            let timing = c.timing();
            let local = c.private_wire();
            if local && c.ready() && now >= c.resume.max(c.wire.idle_at()) {
                c.wire.configure(0, timing, false, true, c.esr() & 2 != 0);
                c.wire.configure(
                    1,
                    timing,
                    false,
                    c.loopback() || c.pins && (c.host_ack || c.wire.next_event().is_some()),
                    false,
                );
                c.wire
                    .inject(0, now, c.offer(now))
                    .expect("one scheduled bxCAN mailbox");
            } else if c.wire.next_event() == Some(now) && c.msr & 0x300 == 0 {
                c.wire.configure(
                    0,
                    timing,
                    c.silent(),
                    c.normal() && c.pins && !c.loopback(),
                    c.esr() & 2 != 0,
                );
            }
            if c.wire.next_event() == Some(now) {
                let e = c.wire.step_one().unwrap();
                self.event(n, now, 0, &e);
            }
        }
    }
    pub fn fault_next(&mut self, n: usize, f: Fault) {
        self.cells[n].wire.fault_next(f)
    }
    pub fn event(&mut self, n: usize, now: u64, id: Node, e: &Event) {
        self.cache.set(None);
        self.now = now;
        let hit = self
            .filters
            .accept(identifier(&e.frame), n, self.cells.len() == 2);
        let c = &mut self.cells[n];
        if !c.enabled
            || c.paused.is_some()
            || !c.pins && !c.loopback() && !e.transmitters.contains(&id) && c.msr & 0x300 == 0
        {
            return;
        }
        c.observe(now, id, e, hit);
        if e.kind != Kind::Start {
            if c.log.len() >= 256 {
                c.log.pop_front();
            }
            c.log.push_back(e.clone());
        }
    }
    pub fn inject(&mut self, n: usize, now: u64, f: CanFrame) -> Result<(), &'static str> {
        let c = &mut self.cells[n];
        if c.external || c.loopback() {
            return Err("CAN port connected to another bus or in loopback");
        }
        if !c.enabled || !c.pins {
            return Err("CAN clock or pins disconnected");
        }
        self.cache.set(None);
        c.wire.configure(1, c.timing(), false, true, false);
        c.wire.inject(1, now, f)
    }
    pub fn monitor(&mut self, n: usize) -> Option<Event> {
        self.cells[n].log.pop_front()
    }
    pub fn ack(&mut self, n: usize, on: bool) {
        self.cells[n].host_ack = on
    }
}

impl CanHost for BxCan {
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
        let c = &self.cells[n];
        let enabled = c.normal() && c.pins && (!c.loopback() || c.ready() && !c.silent());
        PortState {
            hz: None,
            fd: None,
            timing: c.timing(),
            enabled,
            silent: c.silent(),
            passive: c.esr() & 2 != 0,
            request: (enabled && c.ready() && self.now >= c.resume).then(|| c.offer(self.now)),
        }
    }
    fn observe(&mut self, n: usize, id: Node, e: &Event) {
        if !self.cells[n].loopback() || e.transmitters.contains(&id) || e.lost.contains(&id) {
            if self.cells[n].loopback() && e.kind == Kind::Error(Fault::Ack) {
                let mut feedback = e.clone();
                feedback.kind = Kind::Delivered;
                feedback.error_after = None;
                self.event(n, self.now, id, &feedback)
            } else {
                self.event(n, self.now, id, e)
            }
        }
    }
    fn send(&mut self, n: usize, f: CanFrame) -> Result<(), &'static str> {
        if n >= self.cells.len() {
            return Err("unknown CAN controller");
        }
        self.inject(n, self.now, f)
    }
    fn acknowledge(&mut self, n: usize, on: bool) -> Result<(), &'static str> {
        if n >= self.cells.len() {
            return Err("unknown CAN controller");
        }
        self.ack(n, on);
        Ok(())
    }
    fn take_sent(&mut self, n: usize) -> Option<CanFrame> {
        let log = &mut self.cells.get_mut(n)?.log;
        while let Some(e) = log.pop_front() {
            if e.kind == Kind::Delivered && e.transmitters.contains(&OWN) {
                return Some(e.frame);
            }
        }
        None
    }
}
