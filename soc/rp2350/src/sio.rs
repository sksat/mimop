//! RP2350 SIO (single-cycle IO) — vertical slice + multicore MVP.
//!
//! Implements CPUID, the GPIO lo/hi banks, and the inter-core FIFO. The
//! RP2350 register layout interleaves lo/hi pairs (datasheet §3.1.11), so
//! the SET/CLR/XOR offsets differ from RP2040:
//!
//! | offset | lo register   | offset | hi register      |
//! |--------|---------------|--------|------------------|
//! | 0x000  | CPUID         |        |                  |
//! | 0x004  | GPIO_IN       | 0x008  | GPIO_HI_IN       |
//! | 0x010  | GPIO_OUT      | 0x014  | GPIO_HI_OUT      |
//! | 0x018  | GPIO_OUT_SET  | 0x01C  | GPIO_HI_OUT_SET  |
//! | 0x020  | GPIO_OUT_CLR  | 0x024  | GPIO_HI_OUT_CLR  |
//! | 0x028  | GPIO_OUT_XOR  | 0x02C  | GPIO_HI_OUT_XOR  |
//! | 0x030  | GPIO_OE       | 0x034  | GPIO_HI_OE       |
//! | 0x038  | GPIO_OE_SET   | 0x03C  | GPIO_HI_OE_SET   |
//! | 0x040  | GPIO_OE_CLR   | 0x044  | GPIO_HI_OE_CLR   |
//! | 0x048  | GPIO_OE_XOR   | 0x04C  | GPIO_HI_OE_XOR   |
//!
//! Inter-core FIFO (datasheet §3.1.4) lives in this same window:
//!
//! | offset | register   | semantics                                        |
//! |--------|------------|--------------------------------------------------|
//! | 0x050  | FIFO_ST    | bit0=VLD (own RX !empty), bit1=RDY (tx !full),   |
//! |        |            | bit2=WOF (sticky overflow), bit3=ROE (sticky     |
//! |        |            | read-empty). Writes are W1C against WOF/ROE.     |
//! | 0x054  | FIFO_WR    | write: push to *other* core's RX FIFO (4-deep). |
//! |        |            | Sets WOF if full.                                |
//! | 0x058  | FIFO_RD    | read: pop from *own* RX FIFO. Returns 0 and     |
//! |        |            | sets ROE on empty.                               |
//!
//! Hardware spinlocks (datasheet §3.1.4, registers §3.1.11):
//!
//! | offset        | register    | semantics                                  |
//! |---------------|-------------|--------------------------------------------|
//! | 0x05C         | SPINLOCK_ST | RO bitmap of all 32 locks (1 = locked)     |
//! | 0x100..=0x17C | SPINLOCKn   | read: claim — returns `1 << n` if this read|
//! |               |             | claimed the lock, 0 if already locked.     |
//! |               |             | write (any value): release.                |
//!
//! Both cores share one lock set; the same-cycle tie ("core 0 wins") falls
//! out of the fixed core 0 → core 1 step order. RP2350 banks the locks per
//! security domain (Secure / Non-secure SIO); the emulator has no
//! TrustZone model and runs everything Secure, so only the Secure bank at
//! `SIO_BASE` exists (the Non-secure SIO alias is not decoded).
//! [`Sio::debug_read`] reports what a claim *would* return without
//! claiming.
//!
//! RP2350-E2 (all silicon revisions) is modelled: the SIO decoder detects
//! spinlock writes on address bit 8, so a write to any offset in
//! 0x180..=0x1FC (doorbells, PERI_NONSEC, RISC-V soft IRQ / MTIME, TMDS)
//! also releases SPINLOCK[(offset - 0x180) / 4]. Reads there are decoded
//! correctly and never claim.
//!
//! Each core has a TMDS encoder ([`crate::tmds::SioTmds`]). The Cortex-M33 has hardware divide, so RP2040's SIO
//! divider has no RP2350 counterpart at all.

#[cfg(test)]
mod interp_tests;
use crate::tmds::{SioTmds, TMDS_CTRL, TMDS_POP_DOUBLE_L2};
use mimop::derived_clock::DerivedClock;
use mimop_rp_common::gpio::GpioState;
use mimop_rp_common::interp::{Interp, Shift};

/// Capacity of each inter-core FIFO direction. The hardware spec (and the
/// RP2040 sibling implementation) both fix this at 4 words.
pub const FIFO_CAPACITY: usize = 4;

/// SIO FIFO IRQ number on each core's NVIC (RP2350 datasheet §3.1.4).
/// Setting the IRQ is symmetric: when core0 pushes to FIFO_WR, the value
/// lands in core1's RX FIFO and pends IRQ `SIO_IRQ_FIFO` on core1's NVIC
/// (and vice versa). On RP2350 the line is `SIO_IRQ_FIFO = 25`.
pub const SIO_IRQ_FIFO: u8 = 25;

/// Inter-core FIFO — one 4-deep VecDeque per direction plus per-core sticky
/// WOF/ROE flags.
///
/// Convention (matches RP2040):
/// - core 0 FIFO_WR → push onto `fifo_0to1` (core 1 reads)
/// - core 1 FIFO_WR → push onto `fifo_1to0` (core 0 reads)
/// - VLD (bit 0 of FIFO_ST) for core N: "core N's own RX is non-empty"
/// - RDY (bit 1) for core N: "the FIFO core N writes into is not full"
/// - WOF (bit 2): sticky per-core, set when core N pushes into a full FIFO
/// - ROE (bit 3): sticky per-core, set when core N reads an empty FIFO
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct InterCoreFifo {
    fifo_0to1: std::collections::VecDeque<u32>,
    fifo_1to0: std::collections::VecDeque<u32>,
    wof: [bool; 2],
    roe: [bool; 2],
}

impl InterCoreFifo {
    pub(crate) fn irq(&self, id: usize) -> bool {
        self.has_rx(id as u32) | self.wof[id] | self.roe[id]
    }

    pub(crate) fn errors(&self) -> bool {
        self.wof != [false; 2] || self.roe != [false; 2]
    }
    pub fn valid_saved_state(&self) -> bool {
        self.fifo_0to1.len() <= FIFO_CAPACITY && self.fifo_1to0.len() <= FIFO_CAPACITY
    }

    /// Compose FIFO_ST for `core_id` from the current FIFO state and the
    /// per-core sticky WOF/ROE flags.
    pub fn read_st(&self, core_id: u32) -> u32 {
        let (rx, tx) = match core_id {
            0 => (&self.fifo_1to0, &self.fifo_0to1),
            _ => (&self.fifo_0to1, &self.fifo_1to0),
        };
        let vld = if !rx.is_empty() { 1 } else { 0 };
        let rdy = if tx.len() < FIFO_CAPACITY { 2 } else { 0 };
        let wof = if self.wof[core_id as usize] { 4 } else { 0 };
        let roe = if self.roe[core_id as usize] { 8 } else { 0 };
        vld | rdy | wof | roe
    }

    /// Non-destructive peek (used for debug reads).
    pub fn peek_rd(&self, core_id: u32) -> Option<u32> {
        match core_id {
            0 => self.fifo_1to0.front().copied(),
            _ => self.fifo_0to1.front().copied(),
        }
    }

    /// Pop from `core_id`'s own RX FIFO. Returns 0 and latches ROE on empty.
    pub fn read_rd(&mut self, core_id: u32) -> u32 {
        let rx = match core_id {
            0 => &mut self.fifo_1to0,
            _ => &mut self.fifo_0to1,
        };
        match rx.pop_front() {
            Some(v) => v,
            None => {
                self.roe[core_id as usize] = true;
                0
            }
        }
    }

    /// Push `value` into the *other* core's RX FIFO. Returns `true` on
    /// success, `false` on overflow (and latches WOF in that case).
    pub fn write_wr(&mut self, core_id: u32, value: u32) -> bool {
        let tx = match core_id {
            0 => &mut self.fifo_0to1,
            _ => &mut self.fifo_1to0,
        };
        if tx.len() >= FIFO_CAPACITY {
            self.wof[core_id as usize] = true;
            false
        } else {
            tx.push_back(value);
            true
        }
    }

    /// W1C against the sticky flags. Bit 2 clears WOF, bit 3 clears ROE.
    /// VLD/RDY are derived from FIFO contents and are not touched by writes.
    pub fn write_st(&mut self, core_id: u32, value: u32) {
        if value & 4 != 0 {
            self.wof[core_id as usize] = false;
        }
        if value & 8 != 0 {
            self.roe[core_id as usize] = false;
        }
    }

    /// Pop the most-recently-pushed value from `core_id`'s RX FIFO.
    /// Used by the boot protocol so the system layer can intercept Core 0
    /// writes intended for the (still-dormant) Core 1 ROM stub.
    pub fn pop_back_rx(&mut self, core_id: u32) -> Option<u32> {
        match core_id {
            0 => self.fifo_1to0.pop_back(),
            _ => self.fifo_0to1.pop_back(),
        }
    }

    /// Push a value directly into `core_id`'s RX FIFO. Used by the boot
    /// protocol to inject ROM echo responses.
    ///
    /// Never grows the FIFO past [`FIFO_CAPACITY`]: a push into a full FIFO
    /// is dropped. The real core1 ROM would instead block on its FIFO write
    /// until core 0 pops, but firmware can reach this state (stray words
    /// written to FIFO_WR while core 1 is dormant, never popped), so it must
    /// not panic. pico-sdk's launch handshake pops every reply, so it never
    /// hits the drop.
    pub fn push_rx(&mut self, core_id: u32, value: u32) {
        let rx = match core_id {
            0 => &mut self.fifo_1to0,
            _ => &mut self.fifo_0to1,
        };
        if rx.len() < FIFO_CAPACITY {
            rx.push_back(value);
        }
    }

    /// Drain a single core's RX FIFO. Used by the boot protocol on Reset.
    pub fn drain_rx(&mut self, core_id: u32) {
        match core_id {
            0 => self.fifo_1to0.clear(),
            _ => self.fifo_0to1.clear(),
        }
    }

    /// True iff `core_id`'s own RX FIFO has data — wires `SIO_IRQ_FIFO` on
    /// that core's NVIC (level-sensitive on VLD).
    pub fn has_rx(&self, core_id: u32) -> bool {
        match core_id {
            0 => !self.fifo_1to0.is_empty(),
            _ => !self.fifo_0to1.is_empty(),
        }
    }
}

/// Side effect of an SIO register write that the system loop must act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SioWriteEffect {
    None,
    /// A GPIO out/oe register changed — re-resolve pin state.
    GpioDirty,
    /// A successful FIFO push: the *target* core should latch its
    /// SIO_IRQ_FIFO line and (for SDK code) wake from WFE.
    FifoEvent {
        target_core: u32,
    },
}

/// RP2350 SIO block (subset + multicore MVP).
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Sio {
    /// GPIO0-31.
    pub gpio: GpioState,
    /// GPIO32-47 + QSPI/USB pins (hi bank window).
    pub gpio_hi: GpioState,
    /// The system-owned host layer enables pad loopback without changing legacy raw SIO tests.
    host_input_active: bool,
    /// Inter-core 4-deep FIFOs (both directions) — see [`InterCoreFifo`].
    pub fifo: InterCoreFifo,
    /// Hardware spinlock state, bit n = SPINLOCKn claimed (SPINLOCK_ST).
    spinlocks: u32,
    pub(crate) ns_fifo: InterCoreFifo,
    ns_spinlocks: u32,
    pub(crate) ns_bell: [u8; 2],
    peri_ns: [u32; 2],
    e2_alias: bool,
    #[serde(skip)]
    pub(crate) e1: bool,
    interp: [[Interp; 2]; 2],
    tmds: [SioTmds; 2],
    pub(crate) interrupts: Interrupts,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Interrupts {
    pub bell: [u8; 2],
    pub soft: u32,
    last_set: u32,
    set_tick: u64,
    ctrl: u32,
    pub time: u64,
    pub compare: [u64; 2],
    tick: u64,
    /// Ticks of the generator in the TICKS block (§8.5), counted up to `seen`.
    reference: DerivedClock,
    seen: u64,
    /// Tick of the next count, or 0 when it has to be computed.
    #[serde(skip)]
    next: u64,
}

impl Default for Interrupts {
    fn default() -> Self {
        Self {
            bell: [0; 2],
            soft: 0,
            last_set: 0,
            set_tick: 0,
            ctrl: 13,
            time: 0,
            compare: [u64::MAX; 2],
            tick: 0,
            reference: DerivedClock::new(crate::timer::SYS_CLK_HZ / 1_000_000, 1),
            seen: 0,
            next: 0,
        }
    }
}

impl Interrupts {
    pub fn valid(&self, now: u64) -> bool {
        self.tick <= now
            && self.set_tick <= self.tick
            && self.soft <= 3
            && self.last_set <= 3
            && self.ctrl <= 15
            && self.reference.valid()
    }
    pub fn reset_at(&mut self, now: u64) {
        self.tick = now;
    }
    pub fn defer_reference(&mut self, start: u64, n: u64) {
        self.reference.defer(start, n);
        self.next = 0;
    }
    /// The tick generator changed its rate or phase.
    pub fn set_reference(&mut self, now: u64, reference: &DerivedClock) {
        self.advance(now.max(self.tick));
        self.reference.clone_from(reference);
        self.seen = self.reference.at(now);
        self.next = 0;
    }
    pub fn advance(&mut self, now: u64) {
        match self.ctrl & 3 {
            3 => self.time = self.time.wrapping_add(now - self.tick),
            1 if now >= self.next => {
                let count = self.reference.at(now);
                self.time = self.time.wrapping_add(count.wrapping_sub(self.seen));
                self.seen = count;
                self.next = self.reference.next_change(now);
            }
            _ => {}
        }
        self.tick = now;
    }
    pub fn next_increment(&self, now: u64) -> Option<u64> {
        match self.ctrl & 3 {
            3 => None,
            1 => Some(self.reference.next_change(now)),
            _ => Some(u64::MAX),
        }
    }
    pub fn due(&self) -> u64 {
        self.running_due(false)
    }
    pub(crate) fn running_due(&self, reference_stopped: bool) -> u64 {
        let threshold = self.compare[0].min(self.compare[1]);
        if self.bell != [0; 2] || self.time >= threshold {
            return 0;
        }
        let delta = threshold - self.time;
        match self.ctrl & 3 {
            3 => self.tick.saturating_add(delta),
            1 if !reference_stopped => self.reference.tick_of(self.seen.saturating_add(delta)),
            _ => u64::MAX,
        }
    }
    fn read(&self, id: usize, off: u32) -> u32 {
        match off {
            0x180 | 0x184 => self.bell[1 - id] as u32,
            0x188 | 0x18c => self.bell[id] as u32,
            0x1a0 => self.soft * 0x101,
            0x1a4 => self.ctrl,
            0x1b0 => self.time as u32,
            0x1b4 => (self.time >> 32) as u32,
            0x1b8 => self.compare[id] as u32,
            0x1bc => (self.compare[id] >> 32) as u32,
            _ => 0,
        }
    }
    fn write(&mut self, id: usize, off: u32, v: u32) {
        match off {
            0x180 => self.bell[1 - id] |= v as u8,
            0x184 => self.bell[1 - id] &= !(v as u8),
            0x188 => self.bell[id] |= v as u8,
            0x18c => self.bell[id] &= !(v as u8),
            0x1a0 => {
                if self.set_tick != self.tick {
                    self.set_tick = self.tick;
                    self.last_set = 0;
                }
                self.last_set |= v & 3;
                self.soft = (self.soft & !(v >> 8)) | self.last_set;
            }
            0x1a4 => {
                self.ctrl = v & 15;
                self.seen = self.reference.at(self.tick);
                self.next = 0;
            }
            0x1b0 | 0x1b4 | 0x1b8 | 0x1bc => {
                let word = if off & 8 == 0 {
                    &mut self.time
                } else {
                    &mut self.compare[id]
                };
                let shift = (off & 4) * 8;
                *word = (*word & !((u32::MAX as u64) << shift)) | ((v as u64) << shift);
            }
            _ => {}
        }
    }
}

/// SPINLOCK_ST offset.
pub const SPINLOCK_ST: u32 = 0x05C;
/// SPINLOCK0 offset; SPINLOCKn is at `SPINLOCK0 + 4 * n`.
pub const SPINLOCK0: u32 = 0x100;
/// First offset whose writes alias a spinlock release (RP2350-E2).
const E2_ALIAS_BASE: u32 = 0x180;

/// Spinlock index addressed by a *read* at `offset` (SPINLOCK0..31 only).
fn spinlock_read_index(offset: u32) -> Option<u32> {
    (SPINLOCK0..E2_ALIAS_BASE)
        .contains(&offset)
        .then(|| (offset - SPINLOCK0) / 4)
}

/// Spinlock index released by a *write* at `offset`: SPINLOCK0..31, plus
/// the RP2350-E2 alias 0x180..=0x1FF (decoded on address bit 8 only).
fn spinlock_write_index(offset: u32) -> Option<u32> {
    (SPINLOCK0..0x200)
        .contains(&offset)
        .then(|| ((offset - SPINLOCK0) / 4) & 31)
}

impl Sio {
    pub(crate) fn permits(&self, id: u32, off: u32, ns: bool) -> bool {
        match off {
            0x80..=0xff => (self.peri_ns[id as usize] & (1 << ((off >> 6) & 1)) != 0) == ns,
            0x190 | 0x1a0..=0x1bc => !ns,
            TMDS_CTRL..=TMDS_POP_DOUBLE_L2 => (self.peri_ns[id as usize] & 1 << 5 != 0) == ns,
            _ => true,
        }
    }

    pub(crate) fn tmds_valid(&self) -> bool {
        self.tmds.iter().all(SioTmds::valid)
    }

    pub(crate) fn ns_pending(&self) -> bool {
        self.ns_bell != [0; 2] || self.ns_fifo.irq(0) || self.ns_fifo.irq(1)
    }

    pub(crate) fn ns_read(&mut self, id: u32, off: u32) -> u32 {
        match off {
            0 => id,
            0x50 => self.ns_fifo.read_st(id),
            0x58 => self.ns_fifo.read_rd(id),
            0x5c => self.ns_spinlocks,
            0x100..=0x17c => {
                let bit = 1 << spinlock_read_index(off).unwrap();
                let claimed = bit & !self.ns_spinlocks;
                self.ns_spinlocks |= bit;
                claimed
            }
            0x180..=0x18c => self.ns_bell[(id ^ u32::from(off < 0x188)) as usize].into(),
            TMDS_CTRL..=TMDS_POP_DOUBLE_L2 => self.tmds[id as usize].read(off),
            _ => 0,
        }
    }

    pub(crate) fn ns_write(&mut self, id: u32, off: u32, v: u32) -> bool {
        if let Some(n) = spinlock_write_index(off).filter(|_| off < 0x180 || self.e2_alias) {
            self.ns_spinlocks &= !(1 << n);
        }
        match off {
            0x50 => self.ns_fifo.write_st(id, v),
            0x54 => return self.ns_fifo.write_wr(id, v),
            0x180..=0x18c => {
                let bell = &mut self.ns_bell[(id ^ u32::from(off < 0x188)) as usize];
                if off & 4 == 0 {
                    *bell |= v as u8;
                } else {
                    *bell &= !(v as u8);
                }
            }
            TMDS_CTRL..=TMDS_POP_DOUBLE_L2 => self.tmds[id as usize].write(off, v),
            _ => {}
        }
        false
    }

    pub fn new() -> Self {
        Self::with_e2(true)
    }

    pub(crate) fn with_errata(set: crate::errata::ErrataSet) -> Self {
        Self {
            e1: set.has(crate::errata::RP2350_E1),
            ..Self::with_e2(set.has(crate::errata::RP2350_E2))
        }
    }
    pub fn with_e2(enabled: bool) -> Self {
        Self {
            e2_alias: enabled,
            e1: true,
            ..Self::default()
        }
    }

    pub(crate) fn set_host_input(&mut self, levels: u64) {
        self.gpio.set_input(levels as u32);
        self.gpio_hi.set_input((levels >> 32) as u32 & 0xffff);
        self.host_input_active = true;
    }

    pub(crate) fn host_input_active(&self) -> bool {
        self.host_input_active
    }

    /// SPINLOCK_ST: bitmap of claimed spinlocks.
    pub fn spinlock_state(&self) -> u32 {
        self.spinlocks
    }

    /// Claim attempt on SPINLOCKn (the side effect of a read).
    fn claim_spinlock(&mut self, n: u32) -> u32 {
        let bit = 1u32 << n;
        if self.spinlocks & bit != 0 {
            0
        } else {
            self.spinlocks |= bit;
            bit
        }
    }

    fn shift(&self) -> Shift {
        if self.e1 {
            Shift::RotateIntoOverflow
        } else {
            Shift::Rotate
        }
    }

    /// Read an SIO register. FIFO_RD pops the local RX FIFO and SPINLOCKn
    /// claims the lock (side-effecting); every other read is pure.
    pub fn read(&mut self, core_id: u32, offset: u32) -> u32 {
        match offset {
            0x000 => core_id, // CPUID
            0x004 => self.gpio.input(),
            0x008 => self.gpio_hi.input(),
            0x010 => self.gpio.out(), // GPIO_OUT
            0x014 => self.gpio_hi.out(),
            0x030 => self.gpio.oe(), // GPIO_OE
            0x034 => self.gpio_hi.oe(),
            0x050 => self.fifo.read_st(core_id),
            0x058 => self.fifo.read_rd(core_id),
            0x80..=0xff => self.interp[core_id as usize][((offset >> 6) & 1) as usize]
                .read(offset, self.shift()),
            SPINLOCK_ST => self.spinlocks,
            0x190 => self.peri_ns[core_id as usize],
            0x180..=0x1bc => self.interrupts.read(core_id as usize, offset),
            TMDS_CTRL..=TMDS_POP_DOUBLE_L2 => self.tmds[core_id as usize].read(offset),
            _ => match spinlock_read_index(offset) {
                Some(n) => self.claim_spinlock(n),
                None => 0,
            },
        }
    }

    /// Non-destructive debug read — never pops the FIFO, latches sticky
    /// flags or claims a spinlock. Mirrors `peek_rd` for FIFO_RD.
    pub fn debug_read(&self, core_id: u32, offset: u32) -> u32 {
        match offset {
            0x000 => core_id,
            0x004 => self.gpio.input(),
            0x008 => self.gpio_hi.input(),
            0x010 => self.gpio.out(),
            0x014 => self.gpio_hi.out(),
            0x030 => self.gpio.oe(),
            0x034 => self.gpio_hi.oe(),
            0x050 => self.fifo.read_st(core_id),
            0x058 => self.fifo.peek_rd(core_id).unwrap_or(0),
            0x80..=0xff => self.interp[core_id as usize][((offset >> 6) & 1) as usize]
                .peek(offset, self.shift()),
            SPINLOCK_ST => self.spinlocks,
            0x190 => self.peri_ns[core_id as usize],
            0x180..=0x1bc => self.interrupts.read(core_id as usize, offset),
            TMDS_CTRL..=TMDS_POP_DOUBLE_L2 => self.tmds[core_id as usize].peek(offset),
            // What a claim would return, without claiming.
            _ => match spinlock_read_index(offset) {
                Some(n) if self.spinlocks & (1 << n) == 0 => 1 << n,
                _ => 0,
            },
        }
    }

    /// Write an SIO register. Returns the side effect the system loop must
    /// act on (GPIO re-resolve or inter-core FIFO event).
    pub fn write(&mut self, core_id: u32, offset: u32, value: u32) -> SioWriteEffect {
        self.write_at(core_id, offset, value, self.interrupts.tick)
    }

    pub(crate) fn write_at(
        &mut self,
        core_id: u32,
        offset: u32,
        value: u32,
        tick: u64,
    ) -> SioWriteEffect {
        match offset {
            0x80..=0xff => {
                self.interp[core_id as usize][((offset >> 6) & 1) as usize].write(offset, value);
                return SioWriteEffect::None;
            }
            0x010 => self.gpio.set_out(value),
            0x014 => self.gpio_hi.set_out(value),
            0x018 => self.gpio.set_out_bits(value),
            0x01C => self.gpio_hi.set_out_bits(value),
            0x020 => self.gpio.clr_out_bits(value),
            0x024 => self.gpio_hi.clr_out_bits(value),
            0x028 => self.gpio.xor_out_bits(value),
            0x02C => self.gpio_hi.xor_out_bits(value),
            0x030 => self.gpio.set_oe(value),
            0x034 => self.gpio_hi.set_oe(value),
            0x038 => self.gpio.set_oe_bits(value),
            0x03C => self.gpio_hi.set_oe_bits(value),
            0x040 => self.gpio.clr_oe_bits(value),
            0x044 => self.gpio_hi.clr_oe_bits(value),
            0x048 => self.gpio.xor_oe_bits(value),
            0x04C => self.gpio_hi.xor_oe_bits(value),
            0x050 => {
                self.fifo.write_st(core_id, value);
                return SioWriteEffect::None;
            }
            0x054 => {
                let target = if core_id == 0 { 1 } else { 0 };
                return if self.fifo.write_wr(core_id, value) {
                    SioWriteEffect::FifoEvent {
                        target_core: target,
                    }
                } else {
                    SioWriteEffect::None
                };
            }
            _ => {
                if offset == 0x190 {
                    self.peri_ns[core_id as usize] = value & 0x23;
                }
                self.tmds[core_id as usize].write(offset, value);
                if offset >= E2_ALIAS_BASE {
                    self.interrupts.advance(tick);
                    self.interrupts.write(core_id as usize, offset, value);
                }
                if let Some(n) =
                    spinlock_write_index(offset).filter(|_| offset < E2_ALIAS_BASE || self.e2_alias)
                {
                    self.spinlocks &= !(1u32 << n);
                }
                return SioWriteEffect::None;
            }
        }
        SioWriteEffect::GpioDirty
    }
}

impl mimop::state::RestoreState for InterCoreFifo {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "InterCoreFifo state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpuid_returns_core_id() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x000), 0);
        assert_eq!(sio.read(1, 0x000), 1);
    }

    #[test]
    fn out_set_clr_xor_lo_bank() {
        let mut sio = Sio::new();
        assert_eq!(sio.write(0, 0x018, 1 << 25), SioWriteEffect::GpioDirty);
        assert_eq!(sio.read(0, 0x010), 1 << 25);
        sio.write(0, 0x028, 1 << 25); // XOR off
        assert_eq!(sio.read(0, 0x010), 0);
        sio.write(0, 0x018, 0b11);
        sio.write(0, 0x020, 0b01); // CLR bit0
        assert_eq!(sio.read(0, 0x010), 0b10);
    }

    #[test]
    fn oe_registers_use_rp2350_offsets() {
        let mut sio = Sio::new();
        // 0x038 is OE_SET on RP2350 (0x024 on RP2040).
        sio.write(0, 0x038, 1 << 25);
        assert_eq!(sio.read(0, 0x030), 1 << 25);
        assert!(sio.gpio.pin_oe(25));
        // RP2040's OE_SET offset (0x024) is GPIO_HI_OUT_CLR here.
        let mut sio2 = Sio::new();
        sio2.write(0, 0x024, 1 << 25);
        assert_eq!(sio2.read(0, 0x030), 0, "0x024 must not touch lo OE");
    }

    #[test]
    fn hi_bank_is_independent() {
        let mut sio = Sio::new();
        sio.write(0, 0x01C, 1); // GPIO_HI_OUT_SET bit0 (= GPIO32)
        assert_eq!(sio.read(0, 0x014), 1);
        assert_eq!(sio.read(0, 0x010), 0, "lo bank untouched");
    }

    // ---- Inter-core FIFO -----------------------------------------------

    #[test]
    fn fifo_push_pop_core0_to_core1() {
        let mut sio = Sio::new();
        let eff = sio.write(0, 0x054, 0xDEAD_BEEF);
        assert_eq!(eff, SioWriteEffect::FifoEvent { target_core: 1 });
        // Core 1 sees VLD set, core 0 does not.
        assert_eq!(sio.read(1, 0x050) & 1, 1, "core1 VLD");
        assert_eq!(sio.read(0, 0x050) & 1, 0, "core0 VLD");
        // Core 1 pops it.
        assert_eq!(sio.read(1, 0x058), 0xDEAD_BEEF);
        assert_eq!(sio.read(1, 0x050) & 1, 0, "VLD clears after pop");
    }

    #[test]
    fn fifo_push_pop_core1_to_core0() {
        let mut sio = Sio::new();
        let eff = sio.write(1, 0x054, 0x1234);
        assert_eq!(eff, SioWriteEffect::FifoEvent { target_core: 0 });
        assert_eq!(sio.read(0, 0x050) & 1, 1);
        assert_eq!(sio.read(0, 0x058), 0x1234);
    }

    #[test]
    fn fifo_capacity_four_then_wof() {
        let mut sio = Sio::new();
        for i in 0..4 {
            assert!(matches!(
                sio.write(0, 0x054, i),
                SioWriteEffect::FifoEvent { .. }
            ));
        }
        // 5th push overflows — no event, WOF latched on the *writer*.
        assert_eq!(sio.write(0, 0x054, 99), SioWriteEffect::None);
        assert_eq!(sio.read(0, 0x050) & 4, 4, "core0 WOF latched");
        // Drain on the receive side and verify ordering is preserved.
        for expected in 0..4u32 {
            assert_eq!(sio.read(1, 0x058), expected);
        }
        // W1C clears WOF.
        sio.write(0, 0x050, 4);
        assert_eq!(sio.read(0, 0x050) & 4, 0);
    }

    #[test]
    fn fifo_underflow_sets_roe_w1c_clears() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, 0x058), 0, "empty read returns 0");
        assert_eq!(sio.read(0, 0x050) & 8, 8, "ROE latched");
        sio.write(0, 0x050, 8);
        assert_eq!(sio.read(0, 0x050) & 8, 0);
    }

    #[test]
    fn fifo_st_rdy_reflects_tx_capacity() {
        let mut sio = Sio::new();
        // Empty: both RDY bits set.
        assert_eq!(sio.read(0, 0x050) & 2, 2);
        assert_eq!(sio.read(1, 0x050) & 2, 2);
        // Fill the 0→1 direction: core0 RDY drops, core1 RDY stays high.
        for _ in 0..FIFO_CAPACITY {
            sio.write(0, 0x054, 0);
        }
        assert_eq!(sio.read(0, 0x050) & 2, 0, "core0 RDY clears at full");
        assert_eq!(sio.read(1, 0x050) & 2, 2, "core1 RDY untouched");
    }

    #[test]
    fn debug_read_does_not_pop_fifo() {
        let mut sio = Sio::new();
        sio.write(0, 0x054, 0xABCD);
        assert_eq!(sio.debug_read(1, 0x058), 0xABCD);
        assert_eq!(sio.debug_read(1, 0x058), 0xABCD, "still there");
        // Real read pops.
        assert_eq!(sio.read(1, 0x058), 0xABCD);
        assert!(!sio.fifo.has_rx(1));
    }

    #[test]
    fn fifo_helpers_boot_protocol_path() {
        // pop_back_rx + push_rx are the primitives the boot protocol uses.
        let mut sio = Sio::new();
        sio.write(0, 0x054, 0x5A5A);
        assert!(sio.fifo.has_rx(1));
        assert_eq!(sio.fifo.pop_back_rx(1), Some(0x5A5A));
        assert!(!sio.fifo.has_rx(1));
        sio.fifo.push_rx(0, 0xCAFE);
        assert_eq!(sio.read(0, 0x058), 0xCAFE);
    }

    /// A boot-ROM reply into an already full core-0 RX FIFO is dropped
    /// (the real ROM would block), never grows the FIFO or panics: firmware
    /// can flood FIFO_WR while core 1 is dormant without popping.
    #[test]
    fn push_rx_into_full_fifo_is_dropped_not_panicking() {
        let mut sio = Sio::new();
        for v in 0..10u32 {
            sio.fifo.push_rx(0, 100 + v);
        }
        // Only the first FIFO_CAPACITY replies survive, in order.
        for v in 0..FIFO_CAPACITY as u32 {
            assert_eq!(sio.read(0, 0x058), 100 + v);
        }
        assert_eq!(
            sio.read(0, 0x050) & 1,
            0,
            "VLD clear: nothing beyond capacity"
        );
    }

    // ---- Hardware spinlocks ---------------------------------------------

    #[test]
    fn spinlock_read_claims_and_returns_the_lock_bit() {
        let mut sio = Sio::new();
        for n in [0u32, 5, 31] {
            let off = SPINLOCK0 + 4 * n;
            assert_eq!(sio.read(0, off), 1 << n, "SPINLOCK{n} first claim");
            assert_eq!(sio.read(0, off), 0, "SPINLOCK{n} already locked");
            assert_eq!(sio.read(1, off), 0, "other core also sees it locked");
        }
        assert_eq!(sio.read(0, SPINLOCK_ST), (1 << 0) | (1 << 5) | (1 << 31));
        assert_eq!(sio.spinlock_state(), (1 << 0) | (1 << 5) | (1 << 31));
    }

    #[test]
    fn spinlock_write_of_any_value_releases() {
        let mut sio = Sio::new();
        sio.read(1, SPINLOCK0 + 4 * 7);
        assert_eq!(
            sio.write(0, SPINLOCK0 + 4 * 7, 0xFFFF_FFFF),
            SioWriteEffect::None
        );
        assert_eq!(sio.read(0, SPINLOCK_ST), 0);
        // Releasing an unlocked lock is harmless; the next claim succeeds.
        sio.write(1, SPINLOCK0 + 4 * 7, 0);
        assert_eq!(sio.read(1, SPINLOCK0 + 4 * 7), 1 << 7);
    }

    #[test]
    fn spinlock_st_is_read_only_and_reading_it_does_not_claim() {
        let mut sio = Sio::new();
        assert_eq!(sio.read(0, SPINLOCK_ST), 0);
        sio.write(0, SPINLOCK_ST, 0xFFFF_FFFF);
        assert_eq!(sio.read(0, SPINLOCK_ST), 0);
        sio.read(0, SPINLOCK0 + 4 * 3);
        sio.write(0, SPINLOCK_ST, 0);
        assert_eq!(sio.read(1, SPINLOCK_ST), 1 << 3, "write to ST ignored");
    }

    #[test]
    fn spinlock_debug_read_never_claims() {
        let mut sio = Sio::new();
        let off = SPINLOCK0 + 4 * 9;
        assert_eq!(sio.debug_read(0, off), 1 << 9, "would claim");
        assert_eq!(sio.debug_read(0, off), 1 << 9, "still free");
        assert_eq!(sio.spinlock_state(), 0);
        sio.read(0, off);
        assert_eq!(sio.debug_read(1, off), 0, "locked");
        assert_eq!(sio.debug_read(1, SPINLOCK_ST), 1 << 9);
        assert_eq!(sio.spinlock_state(), 1 << 9);
    }

    /// RP2350-E2: writes at 0x180..=0x1FC release the lock 0x80 below;
    /// reads there are decoded correctly and never claim.
    #[test]
    fn e2_high_register_writes_alias_spinlock_release() {
        let mut sio = Sio::new();
        for n in 0..32u32 {
            sio.read(0, SPINLOCK0 + 4 * n);
        }
        assert_eq!(sio.spinlock_state(), u32::MAX);
        let released = !(1u32 | (1 << 31) | (1 << 17));
        sio.write(0, 0x180, 1); // DOORBELL_OUT_SET -> SPINLOCK0
        sio.write(1, 0x1FC, 0); // -> SPINLOCK31
        sio.write(0, 0x180 + 4 * 17, 0); // -> SPINLOCK17
        assert_eq!(sio.spinlock_state(), released);
        // Reads above 0x17C neither claim nor alias.
        assert_eq!(sio.read(0, 0x180), 1);
        assert_eq!(sio.read(0, 0x1FC), 0);
        assert_eq!(sio.spinlock_state(), released);
        // Offsets past the alias window leave the locks alone.
        sio.write(0, 0x200, 0);
        sio.write(0, 0x0FC, 0);
        assert_eq!(sio.spinlock_state(), released);
    }
}
