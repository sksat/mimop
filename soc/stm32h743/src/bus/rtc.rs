//! RM0433 §§8.7, 46.3. Keep fractional RTCCLK cycles across changes of CPU clock.
use super::*;
use mimop_stm32_common::ip::rtc_v2::{H7, Rtc};

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Domain {
    rtc: Rtc,
    pub(super) at: u64,
    phase: u64,
    denominator: u64,
    clear: [Option<Tick>; 4],
    pub(super) sram_locked: bool,
    #[serde(skip)]
    pub(super) next: Option<Tick>,
}

impl Stm32h743Bus {
    fn rtc_rate(&self) -> (u64, u64) {
        use crate::rcc::registers::*;
        let reg = |o| self.rcc.read(o).unwrap();
        let div = reg(CFGR) >> 8 & 63;
        let (source, pre) = match reg(BDCR) & 0x8300 {
            0x8100 if reg(BDCR) & 2 != 0 => (self.rcc.lse_hz.unwrap_or(0), 1),
            0x8200 if reg(CSR) & 2 != 0 => (32000, 1),
            0x8300 if !self.power.deep() && div >= 2 && reg(CR) & (1 << 17) != 0 => {
                (self.rcc.input().0.unwrap_or(0), div)
            }
            _ => (0, 1),
        };
        (
            source.into(),
            u64::from(self.rcc.clocks().cpu_hz) * u64::from(pre),
        )
    }
    pub(super) fn valid_rtc(&self) -> bool {
        self.rtc.rtc.valid()
            && self.rtc.at <= self.now.0
            && self.rtc.clear.iter().flatten().all(|t| *t > self.now)
            && self.rtc.phase < self.rtc.denominator.max(1)
    }
    pub(crate) fn rtc_wake(&self) -> bool {
        self.rtc.rtc.lines() != 0
    }
    pub(super) fn rtc_pins(&self) -> bool {
        self.rtc.rtc.watching_pins()
    }
    pub(super) fn sample_rtc(&mut self) {
        self.sync_rtc(self.now);
        // Backup-domain inputs remain connected with GPIO in analog mode.
        let level = |id, pin: usize| {
            let port = self.gpio(id);
            u8::from(
                port.external_inputs()[pin].unwrap_or_else(|| port.pad_levels() & (1 << pin) != 0),
            )
        };
        let pins = level(PortId::C, 13) | (level(PortId::I, 8) << 1) | (level(PortId::C, 1) << 2);
        let old = self.rtc.rtc.lines();
        self.rtc.rtc.inputs(H7, pins);
        self.update_rtc(old);
    }
    pub(super) fn reset_rtc(&mut self) {
        self.rtc.rtc.system_reset();
        self.schedule_rtc();
    }
    pub(super) fn write_rtc(&mut self, o: u32, v: u32) -> Result<(), &'static str> {
        if matches!(o, 8 | 64) {
            self.sample_rtc();
        } else {
            self.sync_rtc(self.now);
        }
        let old = self.rtc.rtc.lines();
        let value = if o == 12 {
            // RM0433 §46.6.4. ALRAF through TSF take two APB cycles to clear.
            let pending = self.rtc.rtc.read(12) & !v & 0xf00;
            let clocks = self.rcc.clocks();
            let delay = (2 * u64::from(clocks.cpu_hz)).div_ceil(u64::from(clocks.pclk4_hz.max(1)));
            for (i, t) in self.rtc.clear.iter_mut().enumerate() {
                if pending & (256 << i) != 0 {
                    t.get_or_insert(Tick(self.now.0.saturating_add(delay)));
                }
            }
            v | 0xf00
        } else {
            v
        };
        self.rtc.rtc.write(H7, o, value)?;
        self.update_rtc(old);
        Ok(())
    }
    pub(super) fn read_rtc(&mut self, o: u32) -> u32 {
        self.sync_rtc(self.now);
        self.rtc.rtc.read(o)
    }
    pub(super) fn sync_rtc(&mut self, at: Tick) {
        let elapsed = at.0 - self.rtc.at;
        if elapsed == 0 {
            return;
        }
        self.rtc.at = at.0;
        let (hz, den) = self.rtc_rate();
        let old = self.rtc.rtc.lines();
        let mut changed = false;
        if hz != 0 {
            let total = u128::from(elapsed) * u128::from(hz) + u128::from(self.rtc.phase);
            self.rtc.phase = (total % u128::from(den)) as u64;
            let n = (total / u128::from(den)) as u64;
            if n != 0 {
                self.rtc.rtc.advance_clock(n, !self.power.deep());
                changed = true;
            }
        }
        for (i, t) in self.rtc.clear.iter_mut().enumerate() {
            if t.is_some_and(|due| due <= at) {
                self.rtc.rtc.clear_events(256 << i);
                *t = None;
                changed = true;
            }
        }
        if changed {
            self.update_rtc(old);
        }
    }
    fn update_rtc(&mut self, old: u32) {
        if self.rtc.rtc.take_sram_protection() {
            self.rtc.sram_locked = true;
        }
        let lines = self.rtc.rtc.lines();
        if lines != old {
            self.exti.rtc(old, lines);
            self.lines_dirty = true;
            self.exti_lines_dirty = true;
        }
        self.schedule_rtc();
    }
    pub(crate) fn schedule_rtc(&mut self) {
        let (hz, den) = self.rtc_rate();
        let d = &mut self.rtc;
        d.next = d.clear.into_iter().flatten().min();
        self.deadline.set(None);
        if hz == 0 {
            return;
        }
        if d.denominator != den {
            d.phase =
                (u128::from(d.phase) * u128::from(den) / u128::from(d.denominator.max(1))) as u64;
            d.denominator = den;
        }
        if let Some(n) = d.rtc.next_cycles() {
            let delta =
                (u128::from(n) * u128::from(den) - u128::from(d.phase)).div_ceil(u128::from(hz));
            let event = u64::try_from(delta)
                .ok()
                .and_then(|dt| d.at.checked_add(dt))
                .map(Tick);
            d.next = d.next.into_iter().chain(event).min();
        }
    }
}
