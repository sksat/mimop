//! Rx handler: acceptance filters, Rx FIFOs, dedicated Rx buffers and debug messages.
//! RM0433 §§56.4.3, 56.4.19, 56.4.22 and 56.4.23.
use super::{
    RAM_WORDS,
    cell::{Ram, Ring, ir},
};
use mimop::can::CanFrame;
use serde::{Deserialize, Serialize};

/// Words of a data field for the codes of RXESC and TXESC.
pub(super) fn data_words(code: u32) -> usize {
    [2, 3, 4, 5, 6, 8, 12, 16][(code & 7) as usize]
}
/// Start address fields hold byte addresses whose two lower bits read as zero.
pub(super) fn word(start: u32, index: u32, size: usize) -> usize {
    ((start & 0xfffc) / 4) as usize + index as usize * size
}

/// What a filter does with a frame.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Reject,
    Fifo(usize),
    Buffer(u32),
    /// Debug message A, B or C and its buffer.
    Debug(u32, u32),
    /// High priority without storage.
    Notice,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Rx {
    gfc: u32,
    lists: [u32; 2],
    xidam: u32,
    hpms: u32,
    new: [u32; 2],
    config: [u32; 2],
    pub fifos: [Ring; 2],
    buffers: u32,
    sizes: u32,
    debug: u32,
    pub stamp: u32,
    /// List (extended or not) and index of the filter that matched the last frame.
    pub accepted: Option<(bool, u32)>,
}
impl Default for Rx {
    fn default() -> Self {
        Self {
            gfc: 0,
            lists: [0; 2],
            xidam: 0x1fff_ffff,
            hpms: 0,
            new: [0; 2],
            config: [0; 2],
            fifos: Default::default(),
            buffers: 0,
            sizes: 0,
            debug: 0,
            stamp: 0,
            accepted: None,
        }
    }
}

impl Rx {
    fn size(&self, n: usize) -> u32 {
        (self.config[n] >> 16 & 127).min(64)
    }
    pub fn valid(&self) -> bool {
        (0..2).all(|n| self.fifos[n].valid(self.size(n))) && self.debug < 4
    }
    pub fn clear(&mut self) {
        self.hpms = 0;
        self.fifos = Default::default();
        self.debug = 0;
    }
    /// Returns whether the register exists.
    pub fn write(&mut self, o: u32, v: u32, open: bool) -> bool {
        let set = |reg: &mut u32, mask: u32| {
            if open {
                *reg = v & mask
            }
        };
        match o {
            0x80 => set(&mut self.gfc, 0x3f),
            0x84 => set(&mut self.lists[0], 0xff_fffc),
            0x88 => set(&mut self.lists[1], 0x7f_fffc),
            0x90 => set(&mut self.xidam, 0x1fff_ffff),
            0x94 | 0xa4 | 0xb4 => {}
            0x98 => self.new[0] &= !v,
            0x9c => self.new[1] &= !v,
            0xa0 | 0xb0 => set(&mut self.config[(o >> 4 & 1) as usize], 0xff7f_fffc),
            0xa8 | 0xb8 => {
                let n = (o >> 4 & 1) as usize;
                let size = self.size(n);
                self.fifos[n].acknowledge(v & 63, size);
            }
            0xac => set(&mut self.buffers, 0xfffc),
            0xbc => set(&mut self.sizes, 0x777),
            _ => return false,
        }
        true
    }
    pub fn read(&self, o: u32, flags: u32) -> Option<u32> {
        Some(match o {
            0x80 => self.gfc,
            0x84 => self.lists[0],
            0x88 => self.lists[1],
            0x90 => self.xidam,
            0x94 => self.hpms,
            0x98 => self.new[0],
            0x9c => self.new[1],
            0xa0 | 0xb0 => self.config[(o >> 4 & 1) as usize],
            0xa4 | 0xb4 => {
                let n = (o >> 4 & 1) as usize;
                let (r, size) = (&self.fifos[n], self.size(n));
                let full = size > 0 && r.level == size;
                let lost = r.lost && flags & 8 << (4 * n) != 0;
                (u32::from(n == 1) * self.debug) << 30
                    | u32::from(lost) << 25
                    | u32::from(full) << 24
                    | r.put << 16
                    | r.get << 8
                    | r.level
            }
            0xa8 | 0xb8 => {
                let n = (o >> 4 & 1) as usize;
                self.fifos[n].acknowledged
            }
            0xac => self.buffers,
            0xbc => self.sizes,
            _ => return None,
        })
    }

    fn locked(&self, buffer: u32) -> bool {
        self.new[(buffer / 32) as usize] >> (buffer % 32) & 1 != 0
    }
    /// The first matching filter element, or the rule for frames that match none.
    fn filter(&self, f: &CanFrame, ram: &Ram) -> (Target, Option<u32>, bool) {
        let reject = if f.extended { 1 } else { 2 };
        if f.remote && self.gfc & reject != 0 {
            return (Target::Reject, None, false);
        }
        let list = self.lists[usize::from(f.extended)];
        let count = (list >> 16 & 255).min(if f.extended { 64 } else { 128 });
        for i in 0..count {
            let (code, kind, first, second, id) = if f.extended {
                let at = word(list, i, 2);
                let (a, b) = (ram[at % RAM_WORDS], ram[(at + 1) % RAM_WORDS]);
                let kind = b >> 30;
                let id = if kind == 3 { f.id } else { f.id & self.xidam };
                let ids = (a & 0x1fff_ffff, b & 0x1fff_ffff);
                (a >> 29, if kind == 3 { 0 } else { kind }, ids.0, ids.1, id)
            } else {
                let w = ram[word(list, i, 1) % RAM_WORDS];
                (w >> 27 & 7, w >> 30, w >> 16 & 0x7ff, w & 0x7ff, f.id)
            };
            if code == 0 {
                continue;
            }
            // An element for an Rx buffer compares one identifier, whatever its type is.
            let hit = match kind {
                _ if code == 7 => id == first,
                0 => (first..=second).contains(&id),
                1 => id == first || id == second,
                2 => (id ^ first) & second == 0,
                _ => false,
            };
            if !hit {
                continue;
            }
            let target = match code {
                1 | 5 => Target::Fifo(0),
                2 | 6 => Target::Fifo(1),
                3 => Target::Reject,
                4 => Target::Notice,
                _ => match (second >> 9 & 3, second & 63) {
                    // RM0433 §56.4.3. A locked buffer lets the filtering continue.
                    (0, n) if self.locked(n) => continue,
                    (0, n) => Target::Buffer(n),
                    (message, n) => Target::Debug(message, n),
                },
            };
            return (target, Some(i), matches!(code, 4..=6));
        }
        let rule = self.gfc >> if f.extended { 2 } else { 4 } & 3;
        let target = match rule {
            0 | 1 => Target::Fifo(rule as usize),
            _ => Target::Reject,
        };
        (target, None, false)
    }
    fn element(&self, n: usize, index: u32) -> (usize, usize) {
        let words = data_words(self.sizes >> (4 * n));
        (word(self.config[n], index, words + 2), words)
    }
    fn buffer(&self, index: u32) -> (usize, usize) {
        let words = data_words(self.sizes >> 8);
        (word(self.buffers, index, words + 2), words)
    }
    /// Write the element, or the part of it that had arrived after `bits` bits of the frame.
    fn store(
        &self,
        f: &CanFrame,
        (at, words): (usize, usize),
        filter: Option<u32>,
        bits: Option<usize>,
        ram: &mut Ram,
    ) {
        let id = if f.extended { f.id } else { f.id << 18 };
        let head = [
            u32::from(f.esi) << 31 | u32::from(f.extended) << 30 | u32::from(f.remote) << 29 | id,
            u32::from(filter.is_none()) << 31
                | filter.unwrap_or(0) << 24
                | u32::from(f.fd) << 21
                | u32::from(f.brs) << 20
                | u32::from(f.dlc) << 16
                | self.stamp,
        ];
        let arrived = bits.map_or(usize::MAX, |bits| bits.saturating_sub(39) / 32);
        for (i, w) in head.into_iter().enumerate() {
            ram[(at + i) % RAM_WORDS] = w
        }
        // RXESC limits the stored bytes, and the rest of the data field is dropped.
        for (i, chunk) in f.data.chunks(4).take(words.min(arrived)).enumerate() {
            let mut bytes = [0; 4];
            bytes[..chunk.len()].copy_from_slice(chunk);
            ram[(at + 2 + i) % RAM_WORDS] = u32::from_le_bytes(bytes);
        }
    }
    /// An error ends the frame after its element was partly written. Nothing else changes.
    pub fn spoil(&self, f: &CanFrame, bits: usize, ram: &mut Ram) {
        if bits < 39 {
            return;
        }
        let (target, filter, _) = self.filter(f, ram);
        let place = match target {
            Target::Fifo(n) => {
                let size = self.size(n);
                let full = self.fifos[n].level == size;
                if size == 0 || full && self.config[n] >> 31 == 0 {
                    return;
                }
                self.element(n, self.fifos[n].put)
            }
            Target::Buffer(n) => self.buffer(n),
            _ => return,
        };
        self.store(f, place, filter, Some(bits), ram);
    }
    /// Returns the interrupt flags that the frame raises.
    pub fn receive(&mut self, f: &CanFrame, ram: &mut Ram) -> u32 {
        let (target, filter, priority) = self.filter(f, ram);
        self.accepted = filter.map(|i| (f.extended, i));
        // HPMS.MSI with HPMS.BIDX.
        let mut stored = 0;
        let mut flags = match target {
            Target::Reject | Target::Notice => 0,
            Target::Buffer(n) => {
                self.store(f, self.buffer(n), filter, None, ram);
                self.new[(n / 32) as usize] |= 1 << (n % 32);
                ir::DRX
            }
            Target::Debug(message, n) => {
                if self.follow_debug(message) {
                    self.store(f, self.buffer(n), filter, None, ram);
                }
                0
            }
            Target::Fifo(n) => {
                let (size, overwrite) = (self.size(n), self.config[n] >> 31 != 0);
                let ring = &mut self.fifos[n];
                let full = ring.level == size;
                if size == 0 || full && !overwrite {
                    ring.lost = true;
                    stored = 1 << 6;
                    8 << (4 * n)
                } else {
                    if full {
                        ring.get = (ring.get + 1) % size;
                        ring.level -= 1;
                    }
                    let index = ring.push(size);
                    let level = ring.level;
                    self.store(f, self.element(n, index), filter, None, ram);
                    stored = (2 + n as u32) << 6 | index;
                    let watermark = level == self.config[n] >> 24 & 127 && !full;
                    (1 | u32::from(watermark) << 1 | u32::from(level == size && !full) << 2)
                        << (4 * n)
                }
            }
        };
        if priority {
            flags |= ir::HPM;
            self.hpms = u32::from(f.extended) << 15 | filter.unwrap_or(0) << 8 | stored;
        }
        flags
    }
    /// RXF1S.DMS. Messages A, B and C count only in this order. All three together request
    /// DMA, which this device does not connect, so the state then stays. Returns whether the
    /// message is stored.
    fn follow_debug(&mut self, message: u32) -> bool {
        let next = match (self.debug, message) {
            (0 | 1, 1) => 1,
            (1, 2) => 2,
            (2, 3) => 3,
            (3, _) => return false,
            _ => 0,
        };
        self.debug = next;
        next != 0
    }
}
