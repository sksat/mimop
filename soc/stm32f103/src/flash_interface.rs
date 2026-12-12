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
            // STM32F103.svd reset image with RDPRT clear and erased USER/data fields.
            OBR => 0x03ff_fffc,
            WRPR => !0,
            _ => 0,
        }
    }
    // PGERR is the only modelled error source (PM0075 §3).
    pub(crate) fn irq_line(&self) -> bool {
        self.cr & CR_ERRIE != 0 && self.sr & SR_PGERR != 0
    }
    pub fn set_pgerr(&mut self) {
        self.sr |= SR_PGERR;
    }
    /// A programming request is reported only when the control bank accepts it.
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<&'static str> {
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
                if lanes & value & 0x77 != 0 {
                    return Some("FLASH: flash programming not modelled");
                }
            }
            _ => {}
        }
        None
    }
}
