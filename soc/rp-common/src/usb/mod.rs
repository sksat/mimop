//! RP device controller, RP2040 §4.1.2 and RP2350 §12.7.3.
//! Register offsets are bytes. The bus owner supplies cable, clock and VBUS pin independently.
//! Link changes are immediate. Disconnect cancels the exchange and enters
//! suspend. Bus reset preserves DPRAM and latched completions, clears the
//! address, stall arms and selectors, and cancels the exchange. Only a
//! peripheral reset clears the register bank. SOF timestamps use absolute
//! bus time, four PHY ticks per bit, modulo the 21-bit counter.
use crate::write_kind::WriteKind;
use mimop_core::{
    state::{RestoreState, StateError},
    usb::*,
};
use serde::{Deserialize, Serialize};
mod transfer;
use transfer::Pending;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Variant {
    Rp2040,
    Rp2350,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsupportedHostMode;

const MAIN: usize = 0x40 / 4;
const SIE: usize = 0x4c / 4;
const STATUS: usize = 0x50 / 4;
const DONE: usize = 0x58 / 4;
const CPU: usize = 0x5c / 4;
const ABORT: usize = 0x60 / 4;
const ARM: usize = 0x68 / 4;
const EVENTS: usize = 0x70 / 4;
const WATCHDOG: usize = 0x114 / 4;
const FIRED: u32 = 1 << 20;
const ENABLE: u32 = 1 << 18;
const CONNECTED: u32 = 1 << 16;
const SUSPENDED: u32 = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Controller {
    variant: Variant,
    #[serde(with = "mimop_core::state::array")]
    ram: [u8; 4096],
    #[serde(with = "mimop_core::state::array")]
    r: [u32; 70],
    cable: bool,
    clock: bool,
    vbus: bool,
    edges: u32,
    select: u32,
    queued: u32,
    pending: Option<Pending>,
    deadline: Option<u64>,
}
impl Controller {
    pub fn new(variant: Variant) -> Self {
        let mut r = [0; 70];
        r[0x84 / 4] = 0x1f1f;
        r[0x6c / 4] = 0x100010;
        if variant == Variant::Rp2350 {
            r[MAIN] = 4;
            r[SIE] = 0x8000;
            r[0x74 / 4] = 1;
            r[0x88 / 4] = 248;
        }
        Self {
            variant,
            ram: [0; 4096],
            r,
            cable: false,
            clock: false,
            vbus: false,
            edges: 0,
            select: 0,
            queued: 0,
            pending: None,
            deadline: None,
        }
    }
    pub fn variant(&self) -> Variant {
        self.variant
    }
    fn newer(&self) -> bool {
        self.variant == Variant::Rp2350
    }
    pub fn reset(&mut self) {
        let mut fresh = Self::new(self.variant);
        fresh.ram = self.ram;
        fresh.set_link(self.cable, self.clock, self.vbus);
        *self = fresh;
    }
    pub fn dpram(&self) -> &[u8; 4096] {
        &self.ram
    }
    pub fn dpram_mut(&mut self) -> &mut [u8; 4096] {
        &mut self.ram
    }
    pub fn set_link(&mut self, cable: bool, clock: bool, vbus: bool) {
        self.cable = cable;
        self.clock = clock;
        self.vbus = vbus;
        self.refresh();
    }
    fn level(&mut self, mask: u32, high: bool, irq: u32) {
        if (self.r[STATUS] & mask != 0) != high {
            self.r[STATUS] ^= mask;
            self.edges |= irq;
        }
    }
    fn refresh(&mut self) {
        let p = self.r[0x78 / 4];
        let link = self.pull_up();
        self.level(1, if p & 8 != 0 { p & 4 != 0 } else { self.vbus }, 0);
        if !link && self.r[STATUS] & CONNECTED != 0 {
            self.cancel();
            self.level(SUSPENDED, true, 1 << 14);
        }
        self.level(CONNECTED, link, 1 << 13);
    }
    fn cancel(&mut self) {
        self.pending = None;
        self.deadline = None;
    }
    /// The model has one non-idle state, from token to handshake. Sample
    /// the watchdog on entry, rounding 48 MHz cycles up to a bus bit (minimum one).
    /// Expiry precedes a simultaneous handshake.
    pub fn next_due(&self) -> Option<u64> {
        self.deadline
    }
    pub fn advance(&mut self, at: u64) {
        if self.deadline.is_some_and(|limit| at >= limit) {
            self.deadline = None;
            self.r[WATCHDOG] |= FIRED;
            if self.r[WATCHDOG] & (1 << 19) != 0 {
                self.cancel();
            }
        }
    }
    fn raw(&self) -> u32 {
        let mut bits = self.edges | ((self.r[WATCHDOG] & FIRED) << 2);
        for (src, dst) in [
            (18, 3),
            (31, 5),
            (27, 6),
            (26, 7),
            (25, 8),
            (24, 9),
            (29, 10),
            (0, 11),
            (19, 12),
            (11, 15),
            (17, 16),
            (12, 20),
            (23, 21),
        ] {
            bits |= ((self.r[STATUS] >> src) & 1) << dst;
        }
        for (reg, dst) in [(DONE, 4), (ABORT + 1, 18), (EVENTS, 19)] {
            bits |= u32::from(self.r[reg] != 0) << dst;
        }
        bits
    }
    fn ints(&self) -> u32 {
        self.raw() & self.r[0x90 / 4] | self.r[0x94 / 4]
    }
    pub fn irq(&self) -> bool {
        self.ints() != 0
    }
    pub fn read(&mut self, offset: usize, at: u64) -> u32 {
        self.advance(at);
        match offset {
            0x108 if self.newer() => u32::from(self.pending.is_some()),
            0x48 => {
                self.edges &= !(1 << 17);
                self.r[0x48 / 4]
            }
            0x8c => self.raw(),
            0x98 => self.ints(),
            0x100 if self.newer() => timestamp(at),
            _ if offset.is_multiple_of(4) => self.r.get(offset / 4).copied().unwrap_or(0),
            _ => 0,
        }
    }
    fn mask(&self, offset: usize) -> u32 {
        match offset {
            0 => 0xf007f,
            4..=0x3c => 0x060f007f,
            0x40 => {
                if self.newer() {
                    0x80000007
                } else {
                    0x80000003
                }
            }
            0x4c => {
                if self.newer() {
                    0xff0f8f4e
                } else {
                    0xff078f4e
                }
            }
            0x54 => 0xfffe,
            0x60 => u32::MAX,
            0x68 => 3,
            0x6c => {
                if self.newer() {
                    0x07ff03ff
                } else {
                    0x03ff03ff
                }
            }
            0x74 => {
                if self.newer() {
                    0x8000001f
                } else {
                    15
                }
            }
            0x78 => 63,
            0x7c => {
                if self.newer() {
                    0x0380ff77
                } else {
                    0xff77
                }
            }
            0x80 => {
                if self.newer() {
                    0x79fff
                } else {
                    0x9fff
                }
            }
            0x84 => 0x1f1f,
            0x88 if self.newer() => 0xfff,
            0x90 | 0x94 => {
                if self.newer() {
                    0xffffff
                } else {
                    0xfffff
                }
            }
            0x114 if self.newer() => 0xfffff,
            _ => 0,
        }
    }
    pub fn write(
        &mut self,
        offset: usize,
        value: u32,
        kind: WriteKind,
    ) -> Result<(), UnsupportedHostMode> {
        if !offset.is_multiple_of(4) || offset > 0x114 {
            return Ok(());
        }
        let i = offset / 4;
        let old = self.r[i];
        let x = kind.apply(old, value) & self.mask(offset);
        match offset {
            0x40 if x & 3 == 3 => return Err(UnsupportedHostMode),
            0x50 => {
                self.r[STATUS] &= !(value & 0xff8e1800);
                if value & CONNECTED != 0 {
                    self.edges &= !(1 << 13)
                }
                if value & SUSPENDED != 0 {
                    self.edges &= !(1 << 14)
                }
            }
            0x58 => {
                let next = self.queued & value;
                self.r[DONE] = (old & !value) | next;
                self.r[CPU] = (self.r[CPU] ^ next) & self.r[DONE];
                self.queued &= !value;
            }
            0x60 => {
                // Abort wins over a pending handshake. Ownership is safe at this write.
                if self.pending.is_some_and(|p| p.aborted(x)) {
                    self.cancel();
                }
                self.r[i] = x;
                self.r[i + 1] |= x & !old;
            }
            0x114 if self.newer() => {
                self.r[i] = x | (old & FIRED & !value);
                if x & ENABLE == 0 {
                    self.deadline = None;
                }
            }
            0x64 | 0x70 | 0x110 => self.r[i] &= !value,
            0x10c => self.r[i] &= !((value | value >> 1) & 0x55555555).wrapping_mul(3),
            _ if self.mask(offset) != 0 => {
                self.r[i] = x;
                if offset == 0x4c && value & 4096 != 0 && kind != WriteKind::Clr {
                    self.level(SUSPENDED, false, 1 << 14);
                }
                self.refresh();
            }
            _ => {}
        }
        Ok(())
    }
}
fn timestamp(at: u64) -> u32 {
    ((at as u32) << 2) & 0x1fffff
}

impl RestoreState for Controller {
    fn validate_restored(&self) -> Result<(), StateError> {
        let mut check = self.clone();
        check.refresh();
        let valid = self.r.iter().enumerate().all(|(i, &x)| {
            x & !match i * 4 {
                0x48 => 2047,
                0x50 => {
                    if self.newer() {
                        0xff8f1811
                    } else {
                        0xff0f0811
                    }
                }
                0x58 | 0x5c | 0x64 | 0x70 => u32::MAX,
                0x114 if self.newer() => 0x1fffff,
                0x104 if self.newer() => 0x1fffff,
                0x10c | 0x110 if self.newer() => u32::MAX,
                o => self.mask(o),
            } == 0
        });
        if !valid
            || self.deadline.is_some() && (self.pending.is_none() || self.r[WATCHDOG] & ENABLE == 0)
            || check != *self
            || self.r[MAIN] & 3 == 3
            || self.edges & !0x26000 != 0
            || (self.queued | self.r[CPU]) & !self.r[DONE] != 0
            || self
                .pending
                .is_some_and(|p| !self.pull_up() || !p.valid(self))
        {
            return Err(StateError::InvalidState("USB controller".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
