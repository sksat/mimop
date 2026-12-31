//! RM0008 §§6, 18. The APB configuration handshake uses RTCCLK cycles.
use super::*;
use mimop_stm32_common::ip::rtc_clock::Clock;
use serde::{Deserialize, Serialize};

const BKP: u32 = 0x4000_6c00;
const ALARM: u32 = 1 << 17;
const SYNC: u32 = 8;
const CONFIG: u32 = 16;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Backup {
    pub(super) clock: Clock,
    enable: u32,
    flags: u32,
    prescaler: u32,
    divider: u32,
    count: u32,
    alarm: u32,
    reload: bool,
    busy: u64,
    sync: u64,
    words: [u16; 10],
    tamper: u32,
    status: u32,
    pin: bool,
}
impl Default for Backup {
    fn default() -> Self {
        Self {
            clock: Clock::default(),
            enable: 0,
            flags: 0,
            prescaler: 0x8000,
            divider: 0x8000,
            count: 0,
            alarm: !0,
            reload: false,
            busy: 0,
            sync: 2,
            words: [0; 10],
            tamper: 0,
            status: 0,
            pin: false,
        }
    }
}
impl Backup {
    pub(super) fn valid(&self, now: Tick) -> bool {
        self.clock.valid(now)
            && self.prescaler <= 0xfffff
            && self.divider <= 0xfffff
            && self.sync <= 2
            && self.busy <= 3
    }
    pub(super) fn reset_interface(&mut self) {
        self.enable = 0;
        self.flags &= 7;
        self.sync = 2;
    }
    pub(super) fn compare(&self) -> bool {
        self.enable & 2 != 0 && self.count == self.alarm
    }
    pub(super) fn irqs(&self) -> [bool; 2] {
        [
            self.status & 0x204 == 0x204,
            self.flags & self.enable & 7 != 0,
        ]
    }
    fn distance(&self, target: u32) -> u64 {
        match target.wrapping_sub(self.count) {
            0 => 1 << 32,
            n => n.into(),
        }
    }
    pub(super) fn schedule(&mut self) {
        let mut next = [self.sync, self.busy].into_iter().filter(|v| *v != 0).min();
        if self.flags & CONFIG == 0 && self.busy == 0 {
            let pending = self.enable & !self.flags;
            let mut due = |steps: u64| {
                let cycles =
                    u64::from(self.divider) + 1 + (steps - 1) * (u64::from(self.prescaler) + 1);
                next = Some(next.map_or(cycles, |old| old.min(cycles)));
            };
            if pending & 1 != 0 || self.compare() {
                due(1);
            }
            if self.enable & 2 != 0 {
                due(self.distance(self.alarm));
            }
            if pending & 4 != 0 {
                due(self.distance(0));
            }
        }
        self.clock.schedule(next);
    }
    fn advance(&mut self, now: Tick) {
        let mut n = self.clock.elapsed(now);
        if self.sync != 0 {
            self.sync = self.sync.saturating_sub(n);
            if self.sync == 0 {
                self.flags |= SYNC;
            }
        }
        if self.flags & CONFIG != 0 {
            return;
        }
        let delay = n.min(self.busy);
        self.busy -= delay;
        if self.busy != 0 {
            return;
        }
        n -= delay;
        if n <= self.divider.into() {
            self.divider -= n as u32;
            return;
        }
        let period = u64::from(self.prescaler) + 1;
        n -= u64::from(self.divider) + 1;
        self.divider = self.prescaler - (n % period) as u32;
        let steps = n / period + 1;
        self.flags |= 1;
        if steps >= self.distance(self.alarm.wrapping_add(1)) {
            self.flags |= 2;
        }
        if steps >= self.distance(0) {
            self.flags |= 4;
        }
        self.count = self.count.wrapping_add(steps as u32);
    }
    fn counter(&mut self, o: u32, write: Option<u32>) -> Result<u32, &'static str> {
        if let Some(v) = write.filter(|_| self.busy == 0) {
            if o == 4 {
                self.flags &= v | !15;
                if v & SYNC == 0 && self.sync == 0 {
                    self.sync = 2;
                }
                if self.flags & CONFIG != 0 && v & CONFIG == 0 {
                    self.busy = 3;
                    if self.reload {
                        self.divider = self.prescaler;
                        self.reload = false;
                    }
                }
                self.flags = self.flags & !CONFIG | v & CONFIG;
            } else if self.flags & CONFIG != 0 {
                let half = |word: u32| {
                    if o & 4 == 0 {
                        word & 65535 | v << 16
                    } else {
                        word & 0xffff0000 | v
                    }
                };
                match o {
                    0 => self.enable = v & 7,
                    8 | 12 => {
                        self.prescaler = half(self.prescaler) & 0xfffff;
                        self.reload = true;
                    }
                    24 | 28 => self.count = half(self.count),
                    32 | 36 => self.alarm = half(self.alarm),
                    _ => {}
                }
            }
        }
        let half = |word: u32| if o & 4 == 0 { word >> 16 } else { word & 65535 };
        Ok(match o {
            0 => self.enable,
            4 => self.flags | if self.busy == 0 { 32 } else { 0 },
            8 | 12 => half(self.prescaler),
            16 | 20 => half(self.divider),
            24 | 28 => half(self.count),
            32 | 36 => half(self.alarm),
            _ => return Err("RTC reserved register"),
        })
    }
    fn tampering(&self) -> bool {
        self.tamper & 1 != 0 && self.pin != (self.tamper & 2 != 0)
    }
    fn backup(&mut self, o: u32, write: Option<u32>) -> Result<u32, &'static str> {
        Ok(match o {
            4..=40 => {
                let blocked = self.tampering();
                let word = &mut self.words[(o / 4 - 1) as usize];
                if let Some(v) = write.filter(|_| !blocked) {
                    *word = v as u16;
                }
                (*word).into()
            }
            44 => {
                if write.is_some_and(|v| v != 0) {
                    return Err("BKP_RTCCR calibration or clock output");
                }
                0
            }
            48 => {
                if let Some(v) = write {
                    self.tamper = v & 3;
                }
                self.tamper
            }
            52 => {
                if let Some(v) = write {
                    self.status = (self.status & 0x300 & !(v << 8)) | (v & 4);
                }
                self.status
            }
            _ => return Err("BKP reserved register"),
        })
    }
}

impl Stm32f103Bus {
    pub(super) fn sample_tamper(&mut self) {
        let port = self.gpio(PortId::C);
        let high = port.external_inputs()[13].unwrap_or_else(|| port.pad_levels() & 8192 != 0);
        let d = &mut self.rtc;
        let active = d.tampering();
        d.pin = high;
        if !active && d.tampering() {
            d.words.fill(0);
            d.status |= 0x100;
            if d.status & 4 != 0 {
                d.status |= 0x200;
            }
            self.dirty_lines |= EXTI;
        }
    }
    pub(super) fn bind_rtc(&mut self) {
        use rcc::reg::*;
        let bd = self.rcc.read(BDCR);
        let (hz, div) = match bd & 0x18300 {
            0x8100 if bd & 2 != 0 => (32768, 1),
            0x8200 if self.rcc.read(CSR) & 2 != 0 => (40000, 1),
            0x8300 if !self.stopped && self.rcc.read(CR) & (1 << 17) != 0 => {
                (self.rcc.hse.unwrap_or(0), 128)
            }
            _ => (0, 1),
        };
        self.rtc.clock.bind(hz, self.rcc.clocks().hclk_hz, div);
        self.rtc.schedule();
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.events_dirty.set(true);
    }
    pub(super) fn sync_rtc(&mut self) {
        let before = self.rtc.compare();
        self.rtc.advance(self.now);
        let after = self.rtc.compare();
        if before != after {
            self.exti.alarm(ALARM, after);
        }
        self.rtc.schedule();
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.events_dirty.set(true);
        self.dirty_lines |= EXTI;
    }
    pub(super) fn rtc_access(&mut self, address: u32, lanes: u32, write: Option<u32>) -> u32 {
        use rcc::reg::*;
        if self.rcc.read(BDCR) & 65536 != 0 || (write.is_some() && self.pwr.read(0) & 256 == 0) {
            return 0;
        }
        self.sync_rtc();
        let o = address & 0x3fc;
        let write = write.map(|v| v & 65535);
        let result = if !matches!(lanes, 65535 | u32::MAX) {
            Err("RTC/BKP requires halfword or word access")
        } else if address & !1023 == BKP {
            if self.rcc.read(APB1ENR) & !self.rcc.read(APB1RSTR) & (1 << 27) == 0 {
                return 0;
            }
            self.sample_tamper();
            self.rtc.backup(o, write)
        } else {
            self.rtc.counter(o, write)
        };
        self.rtc.schedule();
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        result.unwrap_or_else(|reason| {
            self.attention
                .set_unsupported(format!("unsupported STM32F103 {reason} at {address:#x}"));
            0
        })
    }
}
