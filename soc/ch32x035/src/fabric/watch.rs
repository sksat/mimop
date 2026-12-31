//! IWDG follows HSI/1024 across HCLK changes. WWDG follows gated HCLK.
use super::*;
pub(super) const WWDG: u32 = 2048;
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Watch {
    unlock: bool,
    pr: u32,
    reload: u32,
    loaded: u32,
    pub(super) expiry: Option<u64>,
    control: u32,
    config: u32,
    early: bool,
    next: Option<u64>,
    paused: Option<u64>,
    pub(super) cause: u32,
}
impl Default for Watch {
    fn default() -> Self {
        Self {
            unlock: false,
            pr: 0,
            reload: 4095,
            loaded: 4095,
            expiry: None,
            control: 127,
            config: 127,
            early: false,
            next: None,
            paused: None,
            cause: 1 << 27,
        }
    }
}
impl Watch {
    fn period(&self) -> u64 {
        4096 << ((self.config >> 7) & 3)
    }
    pub(super) fn reset_window(&mut self) {
        self.control = 127;
        self.config = 127;
        self.early = false;
        self.next = None;
        self.paused = None;
    }
    pub(super) fn gate(&mut self, cycles: u64, on: bool) {
        if on {
            if let Some(delta) = self.paused.take() {
                self.next = Some(cycles + delta)
            }
        } else if let Some(t) = self.next.take() {
            self.paused = Some(t.saturating_sub(cycles))
        }
    }
    pub(super) fn flags(&mut self, w: Option<u32>) -> Result<u32, String> {
        if let Some(v) = w {
            if v & 0x01ffffff != 1 << 24 {
                return Err(format!("RCC RSTSCKR {v:#x}"));
            }
            self.cause = 0;
        }
        Ok(self.cause)
    }
}
impl Fabric {
    pub(super) fn watchdog_due(&self) -> u64 {
        self.watch
            .next
            .unwrap_or(u64::MAX)
            .min(self.watch.expiry.map_or(u64::MAX, |t| {
                self.last
                    .saturating_add(t.saturating_sub(self.sync_tick).div_ceil(self.div()))
            }))
    }
    pub(super) fn watch_irq(&self) -> bool {
        self.apb1 & WWDG != 0 && self.watch.early && self.watch.config & 512 != 0
    }
    pub(crate) fn watchdog_event(&mut self) -> bool {
        let w = &mut self.watch;
        if w.expiry.is_some_and(|t| t <= self.now) {
            w.cause |= 1 << 29;
            return true;
        }
        if w.next.is_some_and(|t| t <= self.cycles) {
            if w.control & 127 <= 64 {
                w.cause |= 1 << 30;
                return true;
            }
            w.control -= 1;
            if w.control & 127 == 64 {
                w.early = true;
            }
            w.next = Some(self.cycles + w.period());
        }
        false
    }
    pub(super) fn watchdog(&mut self, a: u32, value: Option<u32>) -> Result<u32, String> {
        let w = &mut self.watch;
        let v = value.unwrap_or_default();
        if a < 0x40003000 && self.apb1 & !self.rst1 & WWDG == 0 {
            return Err("WWDG clock/reset".into());
        }
        match a {
            0x40003000 if value.is_some() => {
                match v {
                    0x5555 => w.unlock = true,
                    0 => w.unlock = false,
                    0xaaaa | 0xcccc => {
                        if v == 0xaaaa {
                            w.loaded = w.reload;
                        }
                        if (v == 0xcccc) != w.expiry.is_some() {
                            w.expiry = Some(
                                self.now + ((4096u64 << w.pr.min(6)) * (1 + u64::from(w.loaded))),
                            );
                        }
                    }
                    _ => return Err(format!("unsupported IWDG key {v:#x}")),
                }
                Ok(0)
            }
            0x40003004 if v <= 7 && (value.is_none() || w.unlock && w.expiry.is_none()) => {
                if value.is_some() {
                    w.pr = v;
                }
                Ok(w.pr)
            }
            0x40003008 if v <= 4095 && (value.is_none() || w.unlock) => {
                if value.is_some() {
                    w.reload = v;
                }
                Ok(w.reload)
            }
            0x4000300c if value.is_none() => Ok(0),
            0x40002c00 if v <= 255 => {
                if value.is_some() {
                    let active = w.control & 128 != 0;
                    let violation = active && w.control & 127 >= w.config & 127;
                    w.control = v | (w.control & 128);
                    if violation || w.control & 0xc0 == 128 {
                        w.control = 128;
                        w.next = Some(self.cycles + 1)
                    } else if !active && v & 128 != 0 {
                        w.next = Some(self.cycles + w.period())
                    }
                }
                Ok(w.control)
            }
            0x40002c04 if v < 1024 => {
                if value.is_some() {
                    w.config = v | (w.config & 512)
                }
                Ok(w.config)
            }
            0x40002c08 if v == 0 => {
                if value.is_some() {
                    w.early = false
                }
                Ok(w.early as u32)
            }
            _ => Err(format!("unsupported watchdog {a:#x} {value:x?}")),
        }
    }
}

impl Watch {
    pub(super) fn valid(&self) -> bool {
        self.pr <= 7
            && self.loaded <= 4095
            && self.reload <= 4095
            && self.control <= 255
            && self.config < 1024
            && self.paused.is_none_or(|v| v <= 32768)
            && !(self.next.is_some() && self.paused.is_some())
    }
}
