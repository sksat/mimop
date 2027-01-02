//! RM0444 RTC and TAMP. Only the calendar engine uses the v2 register encoding.
use super::*;
use mimop_stm32_common::ip::{rtc_clock::Domain, rtc_v2::*};

const CAPS: Capabilities = Capabilities {
    backup_words: 5,
    tampers: 2,
    option_mask: 0,
    extended_tamper: true,
};
const TAMP: u32 = 0x4000_b000;

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct Backup {
    pub(super) domain: Domain,
    enable: u32,
    control: u32,
    filter: u32,
    ier: u32,
}
impl Backup {
    fn sync_filter(&mut self, stamp: bool) -> Result<(), &'static str> {
        let mut cfg = self.filter << 8 | u32::from(stamp) << 7;
        for i in 0..2 {
            let bit = |v: u32| v >> i & 1;
            cfg |= (bit(self.enable) | bit(self.control >> 24) << 1) << (3 * i);
            cfg |= (bit(self.ier) | bit(self.control) << 1 | bit(self.control >> 16) << 2)
                << (16 + 3 * i);
        }
        self.domain.rtc.write(CAPS, TAMPCR, cfg)
    }
    fn status(&mut self) -> u32 {
        let flags = self.domain.rtc.read(ISR);
        (flags >> 8 & 31) | (flags >> 12 & 32)
    }
    fn masked(&mut self) -> u32 {
        let cr = self.domain.rtc.read(CR);
        self.status() & (cr >> 12 & 15 | cr >> 11 & 16 | cr >> 19 & 32)
    }
    fn tamp_status(&mut self) -> u32 {
        self.domain.rtc.read(ISR) >> 13 & 3
    }
    fn access(&mut self, address: u32, write: Option<u32>) -> Result<u32, &'static str> {
        let o = address & 0x3fc;
        let stamp = self.domain.rtc.read(TAMPCR) & 128 != 0;
        if address & !1023 == TAMP {
            let field = match o {
                0 => &mut self.enable,
                4 => &mut self.control,
                12 => &mut self.filter,
                0x2c => &mut self.ier,
                0x30 => return Ok(self.tamp_status()),
                0x34 => return Ok(self.tamp_status() & self.ier),
                0x3c => {
                    if let Some(v) = write {
                        let flags = self.domain.rtc.read(ISR);
                        self.domain
                            .rtc
                            .write(CAPS, ISR, flags & !((v & 3) << 13) | 32)?;
                    }
                    return Ok(0);
                }
                0x100..=0x110 => return self.domain.access(CAPS, BKP0R + o - 0x100, !0, write),
                _ => return Err("TAMP register"),
            };
            if let Some(v) = write {
                *field = match o {
                    0 if v & !3 == 0 || v & !3 == 0xffff0000 => v & 3,
                    4 if v & !0x03030003 == 0 => v,
                    12 if v <= 255 => v,
                    0x2c if v <= 3 => v,
                    _ => return Err("TAMP internal source or reserved bits"),
                };
                self.sync_filter(stamp)?;
                return Ok(0);
            }
            return Ok(*field | if o == 0 { 0xffff0000 } else { 0 });
        }
        let mapped = match o {
            TR | DR | PRER | WUTR | WPR | SHIFTR | TSTR | TSDR | TSSSR => o,
            8 => SSR,
            12 => {
                if let Some(v) = write {
                    self.domain.rtc.write(CAPS, ISR, v | 0x2ff00)?;
                }
                return Ok(self.domain.rtc.read(ISR) & 0x100ff);
            }
            24 => {
                if let Some(v) = write {
                    if v & 0xfc000000 != 0 {
                        return Err("RTC_CR output configuration");
                    }
                    self.domain.rtc.write(CAPS, CR, v)?;
                    if self.domain.rtc.unlocked() && (v & (1 << 25) != 0) != stamp {
                        self.sync_filter(!stamp)?;
                    }
                }
                return Ok(self.domain.rtc.read(CR) | ((self.domain.rtc.read(TAMPCR) & 128) << 18));
            }
            0x28 => CALR,
            0x40 => ALRMAR,
            0x44 => ALRMASSR,
            0x48 => ALRMBR,
            0x4c => ALRMBSSR,
            0x50 => return Ok(self.status()),
            0x54 => return Ok(self.masked()),
            0x5c => {
                if let Some(v) = write {
                    let flags = self.domain.rtc.read(ISR);
                    self.domain.rtc.write(
                        CAPS,
                        ISR,
                        flags & !((v & 31) << 8 | (v & 32) << 12) | 32,
                    )?;
                }
                return Ok(0);
            }
            0x3f0 => return Ok(0),
            0x3f4 => return Ok(0x10),
            0x3f8 => return Ok(0x120033),
            0x3fc => return Ok(0xa3c5dd01),
            _ => return Err("RTC register"),
        };
        self.domain.access(CAPS, mapped, !0, write)
    }
}

impl Stm32g071Bus {
    pub(super) fn rtc_enabled(&self) -> bool {
        self.rcc.read(rcc::reg::APBENR1) & 1024 != 0 && self.rcc.read(rcc::reg::BDCR) & 65536 == 0
    }
    pub(super) fn bind_rtc(&mut self) {
        use rcc::reg::*;
        let bd = self.rcc.read(BDCR);
        let (hz, div) = match bd & 0x18300 {
            0x8100 if bd & 2 != 0 => (32768, 1),
            0x8200 if !self.shutdown() && self.rcc.read(CSR) & 2 != 0 => (32000, 1),
            0x8300 if !self.stopped && self.rcc.read(rcc::reg::CR) & (1 << 17) != 0 => {
                (self.rcc.hse_hz.unwrap_or(0), 32)
            }
            _ => (0, 1),
        };
        self.rtc.domain.clock.bind(hz, self.rcc.hclk_hz(), div);
        self.update_rtc();
    }
    pub(super) fn update_rtc(&mut self) {
        if self.lptim.configured() {
            let levels = self.rtc.domain.rtc.timer_triggers();
            self.lptim.rtc([levels & 15, levels], self.tick);
        }
        let wakeup = self.rtc.domain.rtc.interrupts()[2];
        self.drive_signals(signal::RTC_WAKEUP, u32::from(wakeup) * signal::RTC_WAKEUP);
        self.rtc.domain.schedule(!self.stopped);
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.domain.clock.next);
        self.next_due.set(None);
        let lines = u32::from(self.rtc.masked() != 0) << 19
            | u32::from(self.rtc.tamp_status() & self.rtc.ier != 0) << 21;
        if self.exti.direct_rtc(lines) {
            self.irq_levels |= 4;
        } else {
            self.irq_levels &= !4;
        }
    }
    pub(super) fn sync_rtc(&mut self) {
        self.rtc.domain.advance(self.tick, !self.stopped);
        self.update_rtc();
    }
    pub(super) fn sample_rtc(&mut self) {
        self.rtc.domain.advance(self.tick, true);
        let level = |id: PortId, pin: usize| {
            let port = &self.gpio[id.index()];
            u8::from(
                port.external_inputs()[pin].unwrap_or_else(|| port.pad_levels() & (1 << pin) != 0),
            )
        };
        self.rtc
            .domain
            .rtc
            .inputs(CAPS, level(PortId::C, 13) | (level(PortId::A, 0) << 1));
        self.update_rtc();
    }
    pub(super) fn rtc_access(&mut self, address: u32, write: Option<u32>) -> u32 {
        if !self.rtc_enabled() || (write.is_some() && self.pwr[0] & 256 == 0) {
            return 0;
        }
        if write.is_some() {
            self.sample_rtc();
        } else {
            self.sync_rtc();
        }
        let result = self.rtc.access(address, write);
        self.update_rtc();
        result.unwrap_or_else(|reason| {
            self.attention
                .set_unsupported(format!("unsupported STM32G071 {reason} at {address:#x}"));
            0
        })
    }
    pub(super) fn rtc_peek(&self, address: u32) -> Option<u32> {
        if !self.rtc_enabled() {
            return Some(0);
        }
        let mut copy = self.rtc.clone();
        copy.domain.advance(self.tick, true);
        copy.access(address, None).ok()
    }
}
