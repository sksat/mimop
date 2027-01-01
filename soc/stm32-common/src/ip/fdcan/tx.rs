//! Tx handler: dedicated buffers, Tx FIFO or queue, cancellation and Tx event FIFO.
//! RM0433 §§56.4.3, 56.4.20 and 56.4.21.
use super::{
    RAM_WORDS,
    cell::{Ram, Ring, cc, ir},
    rx::{data_words, word},
};
use mimop::can::CanFrame;
use serde::{Deserialize, Serialize};

/// The buffer being sent, as it was when the frame started.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Current {
    buffer: usize,
    stamp: u32,
    header: [u32; 2],
    /// A continuous Tx trigger leaves the request pending.
    keep: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Tx {
    config: u32,
    size: u32,
    pub pending: u32,
    occurred: u32,
    finished: u32,
    notify: [u32; 2],
    /// Cancellations that wait for the end of a transmission.
    cancel: u32,
    /// Get and put count from the first buffer of the FIFO or queue.
    ring: Ring,
    current: Option<Current>,
    event_config: u32,
    pub events: Ring,
}

impl Tx {
    fn dedicated(&self) -> u32 {
        (self.config >> 16 & 63).min(32)
    }
    fn shared(&self) -> u32 {
        (self.config >> 24 & 63).min(32 - self.dedicated())
    }
    fn queue(&self) -> bool {
        self.config >> 30 & 1 != 0
    }
    fn event_size(&self) -> u32 {
        (self.event_config >> 16 & 63).min(32)
    }
    pub fn valid(&self) -> bool {
        self.ring.valid(self.shared())
            && self.events.valid(self.event_size())
            && self.current.is_none_or(|c| c.buffer < 32)
    }
    pub fn clear(&mut self) {
        self.pending = 0;
        self.occurred = 0;
        self.finished = 0;
        self.cancel = 0;
        self.ring = Ring::default();
        self.events = Ring::default();
        self.current = None;
    }
    fn put(&self) -> Option<u32> {
        let (base, size) = (self.dedicated(), self.shared());
        if !self.queue() {
            return (self.ring.level < size).then_some(self.ring.put);
        }
        (0..size)
            .map(|i| (self.ring.put + i) % size)
            .find(|i| self.pending >> (base + i) & 1 == 0)
    }
    /// Returns the interrupt flags, or `None` for a reserved register.
    pub fn write(&mut self, o: u32, v: u32, open: bool) -> Option<u32> {
        let set = |reg: &mut u32, mask: u32| {
            if open {
                *reg = v & mask
            }
        };
        match o {
            0xc0 => set(&mut self.config, 0x7f3f_fffc),
            0xc8 => set(&mut self.size, 7),
            0xc4 | 0xcc | 0xd8 | 0xdc | 0xf4 => {}
            0xd0 if !open => self.request(v),
            0xd4 if !open => return Some(self.withdraw(v)),
            0xd0 | 0xd4 => {}
            0xe0 => self.notify[0] = v,
            0xe4 => self.notify[1] = v,
            0xf0 => set(&mut self.event_config, 0x3f3f_fffc),
            0xf8 => {
                let size = self.event_size();
                self.events.acknowledge(v & 31, size)
            }
            _ => return None,
        }
        Some(0)
    }
    pub fn read(&self, o: u32) -> Option<u32> {
        Some(match o {
            0xc0 => self.config,
            0xc4 => {
                let base = self.dedicated();
                let put = self.put();
                let index = base + put.unwrap_or(self.ring.put);
                let full = u32::from(put.is_none()) << 21;
                if self.queue() {
                    full | (index & 31) << 16
                } else {
                    let free = self.shared() - self.ring.level;
                    full | (index & 31) << 16 | ((base + self.ring.get) & 31) << 8 | free
                }
            }
            0xc8 => self.size,
            0xcc => self.pending,
            0xd0 | 0xd4 => 0,
            0xd8 => self.occurred,
            0xdc => self.finished,
            0xe0 => self.notify[0],
            0xe4 => self.notify[1],
            0xf0 => self.event_config,
            0xf4 => {
                let (r, size) = (&self.events, self.event_size());
                u32::from(r.lost) << 25
                    | u32::from(size > 0 && r.level == size) << 24
                    | r.put << 16
                    | r.get << 8
                    | r.level
            }
            0xf8 => self.events.acknowledged,
            _ => return None,
        })
    }
    fn request(&mut self, v: u32) {
        let (base, size) = (self.dedicated(), self.shared());
        let configured = ((1u64 << (base + size)) - 1) as u32;
        let added = v & configured & !self.pending;
        for i in base..base + size {
            if added >> i & 1 == 0 {
                continue;
            }
            if self.queue() {
                self.ring.put = (i - base + 1) % size;
            } else if self.ring.level < size {
                self.ring.push(size);
            }
        }
        self.pending |= added;
        self.occurred &= !added;
        self.finished &= !added;
    }
    fn withdraw(&mut self, v: u32) -> u32 {
        let mut flags = 0;
        let requested = v & self.pending;
        // §56.5.41: cancelling a buffer without a request finishes at once.
        let configured = ((1u64 << (self.dedicated() + self.shared())) - 1) as u32;
        let idle = v & configured & !self.pending;
        self.finished |= idle;
        if idle & self.notify[1] != 0 {
            flags |= ir::TCF
        }
        for i in (0..32).filter(|i| requested >> i & 1 != 0) {
            if self.current.is_some_and(|c| c.buffer == i) {
                self.cancel |= 1 << i
            } else {
                flags |= self.complete(i, false, true)
            }
        }
        flags
    }

    fn header(&self, ram: &Ram, i: usize) -> (usize, [u32; 2]) {
        let at = word(self.config, i as u32, data_words(self.size) + 2);
        (at, [ram[at % RAM_WORDS], ram[(at + 1) % RAM_WORDS]])
    }
    /// The pending buffer with the lowest identifier. Of a Tx FIFO, only the oldest counts.
    /// `first` replaces the identifier word of buffer 0.
    pub fn next(&self, ram: &Ram, first: Option<u32>) -> Option<usize> {
        let base = self.dedicated();
        let oldest = base + self.ring.get;
        (0..32u32)
            .filter(|&i| self.pending >> i & 1 != 0 && (i < base || self.queue() || i == oldest))
            .min_by_key(|&i| {
                let (_, [t0, _]) = self.header(ram, i as usize);
                let t0 = first.filter(|_| i == 0).unwrap_or(t0);
                (identifier(t0).priority(), i)
            })
            .map(|i| i as usize)
    }
    pub fn frame(&self, ram: &Ram, i: usize, cccr: u32, passive: bool) -> CanFrame {
        let (at, [t0, t1]) = self.header(ram, i);
        let mut f = identifier(t0);
        f.fd = !f.remote && t1 >> 21 & 1 != 0 && cccr & cc::FDOE != 0;
        f.brs = f.fd && t1 >> 20 & 1 != 0 && cccr & cc::BRSE != 0;
        f.esi = f.fd && (passive || t0 >> 31 != 0);
        f.dlc = (t1 >> 16 & 15) as u8;
        let words = data_words(self.size);
        let length = match f.dlc {
            _ if f.remote => 0,
            n if !f.fd => n.min(8).into(),
            n => [0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 20, 24, 32, 48, 64][n as usize],
        };
        f.data = (0..length)
            .map(|j| {
                // RM0433 §56.5.36: bytes that the buffer does not hold are sent as 0xcc.
                if j / 4 < words {
                    ram[(at + 2 + j / 4) % RAM_WORDS].to_le_bytes()[j % 4]
                } else {
                    0xcc
                }
            })
            .collect();
        f
    }

    /// `t0` is the identifier word that goes to the Tx event FIFO.
    pub fn start(&mut self, ram: &Ram, buffer: usize, t0: Option<u32>, f: &CanFrame, stamp: u32) {
        let (_, [own, t1]) = self.header(ram, buffer);
        let marks = u32::from(f.fd) << 21 | u32::from(f.brs) << 20;
        self.current = Some(Current {
            buffer,
            stamp,
            header: [
                t0.unwrap_or(own) & !(1 << 31) | u32::from(f.esi) << 31,
                t1 & !(3 << 20) | marks,
            ],
            keep: false,
        })
    }
    pub fn keep(&mut self) {
        if let Some(c) = &mut self.current {
            c.keep = true
        }
    }
    /// The frame lost arbitration or was disturbed, and the controller will repeat it.
    pub fn stop(&mut self) {
        self.current = None
    }
    pub fn cancelled(&self) -> bool {
        self.current
            .is_some_and(|c| self.cancel >> c.buffer & 1 != 0)
    }
    /// End the transmission of the current buffer without a repetition.
    pub fn finish(&mut self, ram: &mut Ram, sent: bool, single: bool) -> u32 {
        let Some(c) = self.current.take() else {
            return 0;
        };
        let i = c.buffer;
        let cancelled = self.cancel >> i & 1 != 0;
        self.cancel &= !(1 << i);
        let keep = c.keep && sent && !cancelled;
        let mut flags = self.complete(i, sent, cancelled || !sent);
        if keep {
            self.pending |= 1 << i
        }
        if sent && c.header[1] >> 23 & 1 != 0 {
            flags |= self.record(c, cancelled || single, ram);
        }
        flags
    }
    fn complete(&mut self, i: usize, sent: bool, cancelled: bool) -> u32 {
        let bit = 1 << i;
        let mut flags = 0;
        self.pending &= !bit;
        if sent {
            self.occurred |= bit;
            if self.notify[0] & bit != 0 {
                flags |= ir::TC
            }
        }
        if cancelled {
            self.finished |= bit;
            if self.notify[1] & bit != 0 {
                flags |= ir::TCF
            }
        }
        let (base, size) = (self.dedicated(), self.shared());
        if !self.queue() && self.ring.level > 0 && i as u32 == base + self.ring.get {
            // The get index moves to the next buffer with a request.
            while self.ring.level > 0 && self.pending >> (base + self.ring.get) & 1 == 0 {
                self.ring.get = (self.ring.get + 1) % size;
                self.ring.level -= 1;
            }
            if self.ring.level == 0 {
                flags |= ir::TFE
            }
        }
        flags
    }
    fn record(&mut self, c: Current, cancelled: bool, ram: &mut Ram) -> u32 {
        let size = self.event_size();
        if self.events.level == size {
            self.events.lost = true;
            return 8 << ir::TEF;
        }
        let at = word(self.event_config, self.events.push(size), 2);
        let kind = if cancelled { 2 } else { 1 };
        let [t0, t1] = c.header;
        ram[at % RAM_WORDS] = t0;
        ram[(at + 1) % RAM_WORDS] = t1 & 0xff3f_0000 | kind << 22 | c.stamp;
        let level = self.events.level;
        (1 | u32::from(level == self.event_config >> 24 & 63) << 1 | u32::from(level == size) << 2)
            << ir::TEF
    }
}

pub(super) fn identifier(t0: u32) -> CanFrame {
    let extended = t0 >> 30 & 1 != 0;
    let id = t0 & 0x1fff_ffff;
    CanFrame {
        id: if extended { id } else { id >> 18 },
        extended,
        remote: t0 >> 29 & 1 != 0,
        fd: false,
        brs: false,
        esi: false,
        dlc: 0,
        data: Vec::new(),
    }
}
