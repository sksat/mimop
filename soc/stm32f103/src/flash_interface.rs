//! Flash interface (RM0008 Rev 21 §3.3.3, PM0075 §2–3).
//! Latency constrains clock selection without adding bus stalls.
use crate::merge;
pub mod reg {
    pub const ACR: u32 = 0;
    pub const KEYR: u32 = 4;
    pub const OPTKEYR: u32 = 8;
    pub const SR: u32 = 12;
    pub const CR: u32 = 16;
    pub const AR: u32 = 20;
    pub const OBR: u32 = 28;
    pub const WRPR: u32 = 32;
}
pub mod bit {
    pub const KEY1: u32 = 0x4567_0123;
    pub const KEY2: u32 = 0xcdef_89ab;
    pub const CR_LOCK: u32 = 1 << 7;
    pub const CR_OPTWRE: u32 = 1 << 9;
    pub const CR_ERRIE: u32 = 1 << 10;
    pub const SR_PGERR: u32 = 1 << 2;
}
use bit::*;
use reg::*;
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
enum Key {
    #[default]
    Locked,
    First,
    Open,
    Failed,
}

impl Key {
    fn write(&mut self, value: u32, lanes: u32) {
        *self = match (*self, value, lanes) {
            (Self::Locked, KEY1, u32::MAX) => Self::First,
            (Self::First, KEY2, u32::MAX) => Self::Open,
            _ => Self::Failed,
        }
    }
    fn lock(&mut self) {
        if !matches!(self, Self::Failed) {
            *self = Self::Locked;
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FlashInterface {
    acr: u32,
    sr: u32,
    cr: u32,
    ar: u32,
    key: Key,
    optkey: Key,
    raw: [u8; 16],
    loaded: [u8; 8],
    pending: Option<Operation>,
    #[serde(skip)]
    pub(crate) changed: bool,
}

impl Default for FlashInterface {
    fn default() -> Self {
        Self::new()
    }
}

impl FlashInterface {
    pub fn new() -> Self {
        Self {
            acr: 0x30,
            sr: 0,
            cr: 0,
            ar: 0,
            key: Key::Locked,
            optkey: Key::Locked,
            raw: [
                0xa5, 0x5a, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255, 0,
            ],
            loaded: [0xa5, 255, 255, 255, 255, 255, 255, 255],
            pending: None,
            changed: false,
        }
    }
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            ACR => 0x1f,
            KEYR | OPTKEYR | AR => !0,
            SR => 0x34,
            CR => 0x16f7,
            _ => 0,
        }
    }
    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            ACR => self.acr,
            SR => self.sr,
            CR => {
                self.cr
                    | if matches!(self.key, Key::Open) {
                        0
                    } else {
                        CR_LOCK
                    }
                    | if matches!(self.optkey, Key::Open) {
                        CR_OPTWRE
                    } else {
                        0
                    }
            }
            AR => self.ar,
            OBR => {
                (u32::from(self.protected()) << 1)
                    | (u32::from(self.loaded[1]) << 2)
                    | (u32::from(self.loaded[2]) << 10)
                    | (u32::from(self.loaded[3]) << 18)
            }
            WRPR => u32::from_le_bytes(self.loaded[4..].try_into().unwrap()),
            _ => 0,
        }
    }
    pub(crate) fn irq_line(&self) -> bool {
        self.cr & 4096 != 0 && self.sr & 32 != 0
            || self.cr & CR_ERRIE != 0 && self.sr & (SR_PGERR | 16) != 0
    }
    pub fn set_pgerr(&mut self) {
        self.sr |= SR_PGERR;
    }
    /// A programming request is reported only when the control bank accepts it.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<&'static str> {
        if self.pending.is_some() {
            return None;
        }
        let mask = Self::writable_mask(offset);
        match offset {
            ACR => {
                let v = merge(self.acr, value, lanes, mask);
                self.acr = (v & 31) | ((v & 16) << 1);
            }
            KEYR => self.key.write(value, lanes),
            OPTKEYR => self.optkey.write(value, lanes),
            SR => self.sr &= !(value & lanes & mask),
            AR if matches!(self.key, Key::Open) => self.ar = merge(self.ar, value, lanes, mask),
            CR if matches!(self.key, Key::Open) => {
                self.cr = merge(self.cr, value, lanes, mask & !(CR_LOCK | CR_OPTWRE));
                if lanes & !value & CR_OPTWRE != 0 {
                    self.optkey.lock();
                }
                if lanes & value & CR_LOCK != 0 {
                    self.key.lock();
                }
                if lanes & value & 0x30 != 0 && !matches!(self.optkey, Key::Open) {
                    return Some("FLASH: option programming");
                }
            }
            _ => {}
        }
        None
    }
}
use mimop::time::Tick;
use mimop_stm32_common::ip::flash::Operation;
impl FlashInterface {
    pub(crate) fn deadline(&self) -> Option<Tick> {
        self.pending.as_ref().map(|op| op.due)
    }
    pub(crate) fn complete(&mut self, flash: &mut [u8]) {
        let op = self.pending.take().unwrap();
        if self.cr & 0x30 != 0 {
            let was_locked = self.raw[0] != 0xa5;
            op.apply(&mut self.raw);
            if was_locked && self.protected() && self.raw[0] == 0xa5 {
                flash.fill(255);
            }
        } else {
            op.apply(flash);
        }
        self.sr = (self.sr & !1) | 32;
        self.changed = true;
    }
    pub(crate) fn reload(&mut self, old: &Self) {
        self.raw = old.raw;
        self.loaded = std::array::from_fn(|i| self.raw[2 * i]);
    }
    pub(crate) fn protected(&self) -> bool {
        self.loaded[0] != 0xa5
    }
    pub(crate) fn option_bytes(&self) -> &[u8] {
        &self.raw
    }
    pub(crate) fn option_store(&mut self, now: Tick, hz: u32, i: usize, n: usize, v: u8) {
        if self.read(CR) & (CR_LOCK | CR_OPTWRE | 0x37) != 0x210
            || self.pending.is_some()
            || n != 2
            || self.raw[i..i + 2] != [255; 2]
        {
            self.set_pgerr();
            return;
        }
        let us = if i == 0 && self.protected() && v == 0xa5 {
            20040
        } else {
            40
        };
        self.pending = Some(Operation::new(
            now,
            hz,
            us,
            i,
            2,
            Some(u16::from_le_bytes([v, !v]).into()),
        ));
        self.sr |= 1;
    }
    fn blocked(&self, i: usize) -> bool {
        self.read(WRPR) & (1 << (i / 4096)) == 0 || self.protected() && i < 4096
    }
    // PM0075 §2.3.2. Zero may be programmed over an existing halfword.
    pub(crate) fn program(&mut self, now: Tick, hz: u32, i: usize, n: usize, v: u32, array: &[u8]) {
        if self.blocked(i) {
            self.sr |= 16;
            return;
        }
        if self.read(CR) & (CR_LOCK | 7) != 1
            || self.pending.is_some()
            || n != 2
            || (v != 0 && array[i..i + 2] != [255; 2])
        {
            self.set_pgerr();
            return;
        }
        self.pending = Some(Operation::new(now, hz, 40, i, 2, Some(v.into())));
        self.sr |= 1;
    }
    // PM0075 §2.3.3. Medium-density C8 has 64 pages.
    pub(crate) fn start(&mut self, now: Tick, hz: u32) {
        if self.cr & 64 == 0 {
            return;
        }
        self.cr &= !64;
        if self.read(CR) & 0x237 == 0x220 {
            self.pending = Some(Operation::new(now, hz, 20000, 0, 16, None));
            self.sr |= 1;
            return;
        }
        let i = self.ar.wrapping_sub(0x08000000) as usize;
        let (start, len, us) = match self.cr & 7 {
            4 => (0, 65536, 20_000),
            2 if i < 65536 => (i & !1023, 1024, 20_000),
            _ => {
                self.set_pgerr();
                return;
            }
        };
        if (start..start + len).step_by(1024).any(|i| self.blocked(i)) {
            self.sr |= 16;
            return;
        }
        self.pending = Some(Operation::new(now, hz, us, start, len, None));
        self.sr |= 1;
    }
}
