use super::*;
use std::collections::{BTreeSet, VecDeque};

const EOP: u32 = 1 << 16;
const WRP: u32 = 1 << 17;
const PGS: u32 = 1 << 18;
const STRB: u32 = 1 << 19;
const INC: u32 = 1 << 21;
const ECC: u32 = 1 << 26;
const SECTOR: usize = 128 * 1024;

// DS12110 Rev 11 Table 140, typical microseconds by PSIZE (x8, x16, x32, x64).
const WORD_PROGRAM_US: [u64; 4] = [290, 180, 130, 100];
const SECTOR_ERASE_US: [u64; 4] = [2_000_000, 1_800_000, 1_100_000, 1_000_000];
const MASS_ERASE_US: [u64; 4] = [13_000_000, 8_000_000, 6_000_000, 5_000_000];

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Buffer {
    base: usize,
    data: [u8; 32],
    mask: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
struct Operation {
    erase: bool,
    end: Tick,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub(super) struct Bank {
    pub key: Key,
    pub cr: u32,
    pub flags: u32,
    pub fa: usize,
    pub areas: [u32; 2],
    pub wpsn: u32,
    pub prg: u32,
    buffer: Buffer,
    queue: VecDeque<Operation>,
    bad: BTreeSet<usize>,
}

impl Default for Bank {
    fn default() -> Self {
        Self {
            key: Key::Locked,
            cr: LOCK | PSIZE,
            flags: 0,
            fa: 0,
            areas: [0xfff; 2],
            wpsn: 255,
            prg: 255,
            buffer: Buffer::default(),
            queue: VecDeque::new(),
            bad: BTreeSet::new(),
        }
    }
}

impl Bank {
    pub fn reset(&mut self) {
        // Reload the programming register from the last committed option bytes.
        *self = Self {
            bad: std::mem::take(&mut self.bad),
            areas: self.areas,
            wpsn: self.wpsn,
            prg: self.wpsn,
            ..Self::default()
        };
    }
    pub fn status(&self) -> u32 {
        self.flags | if self.busy() { BSY | QW } else { 0 } | if self.partial() { WBNE } else { 0 }
    }
    pub fn partial(&self) -> bool {
        self.buffer.mask != 0
    }
    pub fn busy(&self) -> bool {
        !self.queue.is_empty()
    }
    pub fn attention(&self) -> bool {
        self.areas.iter().any(|&a| area(a, 0, SIZE))
            || self.busy()
            || self.cr & PG != 0
            || !self.bad.is_empty()
    }
    pub fn next(&self) -> Option<Tick> {
        self.queue.front().map(|op| op.end)
    }
    pub fn end(&self) -> Option<Tick> {
        self.queue.back().map(|op| op.end)
    }
    pub fn advance(&mut self, t: Tick) {
        while self.next().is_some_and(|end| end <= t) {
            self.queue.pop_front();
            self.flags |= EOP;
        }
    }
    pub fn valid(&self, now: Tick) -> bool {
        let mut last = now;
        self.wpsn <= 255
            && self.prg <= 255
            && self.fa < SIZE / 32
            && self.buffer.base < SIZE
            && self.buffer.base.is_multiple_of(32)
            && (!self.partial() || self.cr & PG != 0)
            && self.bad.iter().all(|&w| w < SIZE / 32)
            && (self.cr & LOCK == 0) == (self.key == Key::Unlocked)
            // Untimed host writes can submit an arbitrary backlog.
            && self.queue.iter().all(|op| {
                let ok = op.end > last;
                last = op.end;
                ok
            })
    }
    pub fn clean(&self, pos: usize, n: usize) -> bool {
        self.bad.is_empty()
            || self
                .bad
                .range(pos / 32..=(pos + n - 1) / 32)
                .next()
                .is_none()
    }
    pub fn repair(&mut self, pos: usize, n: usize) {
        self.bad
            .retain(|w| *w * 32 >= pos + n || *w * 32 + 32 <= pos);
    }
    pub fn read(&mut self, pos: usize) -> bool {
        let word = pos / 32;
        if !self.bad.contains(&word) {
            return true;
        }
        if self.flags & ECC == 0 {
            self.fa = word;
        }
        self.flags |= ECC;
        false
    }
    pub fn clear(&mut self, v: u32) {
        self.flags &= !v;
        if v & ECC != 0 {
            self.fa = 0;
        }
    }
    fn protected(&mut self, pos: usize, n: usize) -> bool {
        if self.wpsn & (1 << (pos / SECTOR)) == 0 || self.areas.iter().any(|&a| area(a, pos, n)) {
            self.flags |= WRP;
            true
        } else {
            false
        }
    }
    // At acceptance only the newest earlier request of this kind may remain.
    // Several requests can arrive before time advances, even in one instruction.
    fn wait_for_slot(&self, ctx: &mut Context, erase: bool) {
        if let Some(op) = self
            .queue
            .iter()
            .rev()
            .filter(|op| op.erase == erase)
            .nth(1)
        {
            ctx.stall = ctx.stall.max(op.end);
        }
    }
    // Capture clock and parallelism at acceptance.
    fn schedule(&mut self, ctx: &mut Context, erase: bool, times: [u64; 4]) {
        self.wait_for_slot(ctx, erase);
        let start = self.end().unwrap_or(ctx.now).max(ctx.now).max(ctx.stall);
        let us = times[((self.cr & PSIZE) >> PSIZE.trailing_zeros()) as usize];
        self.queue.push_back(Operation {
            erase,
            end: deadline(start, ctx.hz, us),
        });
    }
    pub fn erase(&mut self, ctx: &mut Context, all: bool) {
        let sector = ((self.cr & SNB) >> SNB.trailing_zeros()) as usize;
        for i in 0..8 {
            if (all || sector == i) && !self.protected(i * SECTOR, SECTOR) {
                ctx.bytes[i * SECTOR..(i + 1) * SECTOR].fill(255);
                self.repair(i * SECTOR, SECTOR);
            } else if !all && sector == i {
                return;
            }
        }
        self.schedule(ctx, true, if all { MASS_ERASE_US } else { SECTOR_ERASE_US });
    }
    fn program(&mut self, ctx: &mut Context, forced: bool) {
        let buf = std::mem::take(&mut self.buffer);
        if buf.mask == 0 || forced && buf.data == [255; 32] || self.protected(buf.base, 32) {
            return;
        }
        // RM0433 §4.3.9. Approximate unpublished ECC by assuming the worst
        // for any nonidentical rewrite of a non-erased word.
        let old = &mut ctx.bytes[buf.base..buf.base + 32];
        if old != [255; 32] && old != buf.data {
            self.bad.insert(buf.base / 32);
        }
        for (byte, new) in old.iter_mut().zip(buf.data) {
            *byte &= new;
        }
        self.schedule(ctx, false, WORD_PROGRAM_US);
    }
    pub fn store(&mut self, ctx: &mut Context, pos: usize, data: &[u8]) {
        if self.cr & PG == 0 || self.flags & (PGS | INC) != 0 {
            self.buffer = Buffer::default();
            self.flags |= PGS;
            return;
        }
        self.wait_for_slot(ctx, false);
        let base = pos & !31;
        if !self.partial() {
            self.buffer.base = base;
            self.buffer.data.fill(255);
        }
        if self.buffer.base != base {
            self.flags |= INC;
            self.buffer = Buffer::default();
            return;
        }
        let off = pos - base;
        let mask = ((1 << data.len()) - 1) << off;
        if self.buffer.mask & mask != 0 {
            self.flags |= STRB;
        }
        self.buffer.mask |= mask;
        self.buffer.data[off..off + data.len()].copy_from_slice(data);
        if self.buffer.mask == u32::MAX {
            self.program(ctx, false);
        }
    }
    pub fn lock(&mut self) {
        self.cr = (self.cr & !PG) | LOCK;
        self.buffer = Buffer::default();
    }
    pub fn control(&mut self, ctx: &mut Context, v: u32, lanes: u32) -> Result<(), Error> {
        if self.key != Key::Unlocked {
            return Ok(());
        }
        let cr = merge(self.cr, v, lanes, CR_WRITABLE);
        if cr & CRC_EN != 0 {
            return Err(Error::Unsupported("FLASH_CR CRC_EN"));
        }
        if self.busy() && (cr ^ self.cr) & PSIZE != 0 {
            ctx.warning = Some("FLASH_CR PSIZE changed while busy");
        }
        self.cr = cr & !(FW | START);
        if cr & FW != 0 {
            self.program(ctx, true);
        }
        if cr & PG == 0 {
            self.buffer = Buffer::default();
        }
        if cr & START != 0 {
            if cr & (SER | BER) == 0 {
                return Err(Error::Unsupported("FLASH_CR START without SER/BER"));
            }
            self.erase(ctx, cr & BER != 0);
        }
        if cr & LOCK != 0 {
            self.key = Key::Locked;
            self.lock();
        }
        Ok(())
    }
}

#[test]
fn invalid_saved_operations() {
    let mut b = Bank::default();
    b.queue.push_back(Operation {
        erase: false,
        end: Tick(5),
    });
    assert!(!b.valid(Tick(5)));
    assert!(b.valid(Tick(4)));
    b.queue.push_back(Operation {
        erase: false,
        end: Tick(4),
    });
    assert!(!b.valid(Tick(0)));
    b.queue[1].end = Tick(6);
    b.queue.push_back(Operation {
        erase: false,
        end: Tick(7),
    });
    assert!(b.valid(Tick(0)));
    b.queue.clear();
    b.bad.insert(SIZE / 32);
    assert!(!b.valid(Tick(0)));
}
