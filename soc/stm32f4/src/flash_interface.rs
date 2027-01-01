//! Flash control registers and main array operations (RM0383 §3.5, RM0390 §3).
use crate::merge;

/// Register offsets (RM0383).
pub mod reg {
    /// ACR offset (RM0383 §3.8).
    pub const ACR: u32 = 0x00;
    /// KEYR offset (RM0383 §3.8).
    pub const KEYR: u32 = 0x04;
    /// OPTKEYR offset (RM0383 §3.8).
    pub const OPTKEYR: u32 = 0x08;
    /// SR offset (RM0383 §3.8).
    pub const SR: u32 = 0x0c;
    /// CR offset (RM0383 §3.8).
    pub const CR: u32 = 0x10;
    /// OPTCR offset (RM0383 §3.8).
    pub const OPTCR: u32 = 0x14;
}

/// Flash control fields and keys (RM0383 §3.5.1, §3.8).
pub mod bit {
    pub const CR_LOCK: u32 = 1 << 31;
    pub const OPTCR_OPTLOCK: u32 = 1;
    pub const SR_PGSERR: u32 = 1 << 7;
    pub const KEY1: u32 = 0x4567_0123;
    pub const KEY2: u32 = 0xcdef_89ab;
    pub const OPTKEY1: u32 = 0x0819_2a3b;
    pub const OPTKEY2: u32 = 0x4c5d_6e7f;
}

// RM0383 §3.8: writable fields, including documented reserved-bit behavior.
const ACR_WRITABLE: u32 = 0x1f0f;
const SR_CLEARABLE: u32 = 0x01f3;
const CR_WRITABLE: u32 = 0x0301_037f;
const OPTCR_WRITABLE: u32 = 0x80ff_ffef;

/// Flash control state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FlashInterface {
    acr: u32,
    sr: u32,
    cr: u32,
    optcr: u32,
    programmed: u32,
    active: u32,
    key: u8,
    optkey: u8,
    pending: Option<Operation>,
}

impl Default for FlashInterface {
    fn default() -> Self {
        Self::new()
    }
}

impl FlashInterface {
    /// Bits accepted by each register's write path (RM0383 §3.8).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::ACR => ACR_WRITABLE,
            reg::KEYR | reg::OPTKEYR => u32::MAX,
            reg::SR => SR_CLEARABLE,
            reg::CR => CR_WRITABLE | bit::CR_LOCK,
            reg::OPTCR => OPTCR_WRITABLE,
            _ => 0,
        }
    }

    /// Power-on locked state.
    pub fn new() -> Self {
        Self {
            acr: 0,
            sr: 0,
            cr: bit::CR_LOCK,
            optcr: 0x0fff_aaed,
            programmed: 0x0fff_aaed,
            active: 0x0fff_aaed,
            key: 0,
            optkey: 0,
            pending: None,
        }
    }

    /// Read a register; key registers are write-only.
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            reg::ACR => self.acr,
            reg::SR => self.sr,
            reg::CR => self.cr,
            reg::OPTCR => self.optcr,
            _ => 0,
        }
    }

    /// Mark an invalid bus flash programming attempt (RM0383 §3.6).
    pub fn set_pgserr(&mut self) {
        self.sr |= bit::SR_PGSERR;
    }

    /// Write selected lanes of a register.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        if self.pending.is_some() {
            return;
        }
        match offset {
            reg::ACR => self.acr = merge(self.acr, value, lanes, ACR_WRITABLE),
            reg::KEYR => {
                // RM0383 §3.5.1: a key write while unlocked poisons the next sequence.
                if self.cr & bit::CR_LOCK == 0 {
                    self.cr |= bit::CR_LOCK;
                    self.key = 3;
                } else if lanes == u32::MAX {
                    self.key = match (self.key, value) {
                        (0, bit::KEY1) => 1,
                        (1, bit::KEY2) => {
                            self.cr &= !(bit::CR_LOCK);
                            2
                        }
                        _ => 3,
                    };
                } else {
                    self.key = 3;
                }
            }
            reg::OPTKEYR if self.programmed & 0xff00 == 0xcc00 => {}
            reg::OPTKEYR => {
                if self.optcr & bit::OPTCR_OPTLOCK == 0 {
                    self.optcr |= bit::OPTCR_OPTLOCK;
                    self.optkey = 3;
                } else if lanes == u32::MAX {
                    self.optkey = match (self.optkey, value) {
                        (0, bit::OPTKEY1) => 1,
                        (1, bit::OPTKEY2) => {
                            self.optcr &= !bit::OPTCR_OPTLOCK;
                            2
                        }
                        _ => 3,
                    };
                } else {
                    self.optkey = 3;
                }
            }
            reg::SR => self.sr &= !(value & lanes & SR_CLEARABLE),
            reg::CR => {
                if self.cr & (bit::CR_LOCK) == 0 {
                    self.cr = merge(self.cr, value, lanes, CR_WRITABLE);
                }
                if value & lanes & (bit::CR_LOCK) != 0 {
                    self.cr |= bit::CR_LOCK;
                    if self.key != 3 {
                        self.key = 0;
                    }
                }
            }
            reg::OPTCR => {
                if self.optcr & bit::OPTCR_OPTLOCK == 0 {
                    self.optcr = merge(self.optcr, value, lanes, OPTCR_WRITABLE);
                }
                if value & lanes & bit::OPTCR_OPTLOCK != 0 {
                    self.optcr |= bit::OPTCR_OPTLOCK;
                    if self.optkey != 3 {
                        self.optkey = 0;
                    }
                }
            }
            _ => {}
        }
    }
}
use mimop::time::Tick;
use mimop_stm32_common::ip::flash::Operation;
impl FlashInterface {
    pub(crate) fn irq(&self) -> bool {
        (self.cr & (1 << 24) != 0 && self.sr & 1 != 0)
            || (self.cr & (1 << 25) != 0 && self.sr & 0x1f2 != 0)
    }
    pub(crate) fn deadline(&self) -> Option<Tick> {
        self.pending.as_ref().map(|op| op.due)
    }
    pub(crate) fn complete(&mut self, flash: &mut [u8]) {
        let op = self.pending.take().unwrap();
        if self.optcr & 2 != 0 {
            if self.regression() {
                flash.fill(255);
            }
            self.optcr &= !2;
            self.programmed = self.optcr | 1;
            if self.programmed & 0xff00 == 0xcc00 {
                self.optcr |= 1;
            }
        } else {
            op.apply(flash);
        }
        self.sr &= !(1 << 16);
        if self.cr & (1 << 24) != 0 {
            self.sr |= 1;
        }
    }
    pub(crate) fn reload(&mut self, old: &Self) {
        self.programmed = old.programmed;
        self.active = self.programmed;
        self.optcr = self.active;
    }
    pub(crate) fn active_options(&self) -> u32 {
        self.active
    }
    pub(crate) fn protected(&self) -> bool {
        self.active & 0xff00 != 0xaa00
    }
    fn regression(&self) -> bool {
        self.programmed & 0xff00 != 0xaa00 && self.optcr & 0xff00 == 0xaa00
    }
    fn protection(&self) -> u8 {
        (if self.active >> 31 != 0 {
            self.active >> 16
        } else {
            !self.active >> 16
        }) as u8
    }
    fn sector(i: usize) -> u32 {
        match i {
            0..65536 => (i >> 14) as u32,
            65536..131072 => 4,
            _ => 4 + (i >> 17) as u32,
        }
    }
    pub(crate) fn level_two(&self) -> bool {
        self.active & 0xff00 == 0xcc00
    }
    pub(crate) fn code_only(&self, i: usize) -> bool {
        self.active >> 31 != 0 && self.protection() & (1 << Self::sector(i)) != 0
    }
    pub(crate) fn pcrop(&mut self, i: usize) -> bool {
        if self.code_only(i) {
            self.sr |= 256;
            true
        } else {
            false
        }
    }
    // RM0383/RM0390 §3.5.3. No external VPP on either Nucleo.
    pub(crate) fn program(&mut self, now: Tick, hz: u32, i: usize, n: usize, v: u32) {
        if self.cr & (bit::CR_LOCK | 7) != 1 || self.pending.is_some() {
            self.set_pgserr();
        } else if self.protection() & (1 << Self::sector(i)) != 0 {
            self.sr |= 16;
        } else if n != 1 << ((self.cr >> 8) & 3) {
            self.sr |= 1 << 6;
        } else if !i.is_multiple_of(n) {
            self.sr |= 1 << 5;
        } else {
            self.pending = Some(Operation::new(now, hz, 16, i, n, Some(v.into())));
            self.sr |= 1 << 16;
        }
    }
    // RM0383/RM0390 §3.5.2. Both RE parts expose sectors 0 through 7.
    pub(crate) fn start(&mut self, now: Tick, hz: u32, f446: bool) {
        if self.pending.is_some() {
            return;
        }
        let psize = ((self.cr >> 8) & 3) as usize;
        let mass = [8000, 5500, if f446 { 8000 } else { 4000 }];
        if self.optcr & 2 != 0 {
            if self.programmed >> 31 != 0
                && !self.regression()
                && (self.programmed & !self.optcr & 0x80ff0000) != 0
            {
                self.optcr = self.programmed;
                self.sr |= 16;
                return;
            }
            let us = if self.regression() {
                mass[psize.min(2)] * 1000
            } else {
                16
            };
            self.pending = Some(Operation::new(now, hz, us, 0, 0, None));
            self.sr |= 65536;
            return;
        }
        if self.cr & (1 << 16) == 0 {
            return;
        }
        self.cr &= !(1 << 16);
        let sn = (self.cr >> 3) & 15;
        let (start, len, ms) = match (self.cr & 7, sn) {
            (4, _) => (0, 512, mass),
            (2, 0..=3) => (16 * sn as usize, 16, [400, 300, 250]),
            (2, 4) => (64, 64, [1200, 700, 550]),
            (2, 5..=7) => (128 * (sn as usize - 4), 128, [2000, 1300, 1000]),
            _ => {
                self.set_pgserr();
                return;
            }
        };
        let Some(&time) = ms.get(psize) else {
            self.sr |= 64;
            return;
        };
        let us = time * 1000;
        let sectors = if len == 512 { 255 } else { 1 << sn };
        if self.protection() & sectors != 0 {
            self.sr |= 16;
            return;
        }
        self.pending = Some(Operation::new(now, hz, us, start * 1024, len * 1024, None));
        self.sr |= 1 << 16;
    }
}
