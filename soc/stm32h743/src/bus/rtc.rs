//! RM0433 §§8.7, 46.3. Keep fractional RTCCLK cycles across changes of CPU clock.
use super::*;
use mimop_stm32_common::ip::rtc_v2::{self, H7, Rtc};

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Domain {
    pub(super) registers: Rtc,
    at: u64,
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
        self.rtc.registers.valid()
            && self.rtc.at <= self.now.0
            && self.rtc.clear.iter().flatten().all(|t| *t > self.now)
            && self.rtc.phase < self.rtc.denominator.max(1)
    }
    pub(super) fn rtc_lines(&self) -> u32 {
        let [alarm, tamper, wake] = self.rtc.registers.interrupts();
        (u32::from(alarm) << 17) | (u32::from(tamper) << 18) | (u32::from(wake) << 19)
    }
    pub(super) fn reset_backup_domain(&mut self) {
        let old = self.rtc_lines();
        // RM0433 §8.4.6. BDRST does not reset backup SRAM.
        self.rtc = Domain {
            at: self.now.0,
            sram_locked: self.rtc.sram_locked,
            ..Default::default()
        };
        self.update_rtc(old);
    }
    pub(crate) fn rtc_wake(&self) -> bool {
        self.rtc_lines() != 0
    }
    pub(super) fn rtc_pins(&self) -> bool {
        self.rtc.registers.watching_pins()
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
        let old = self.rtc_lines();
        self.rtc.registers.inputs(H7, pins);
        self.update_rtc(old);
    }
    pub(super) fn reset_rtc(&mut self) {
        self.rtc.registers.system_reset();
        self.schedule_rtc();
    }
    pub(super) fn write_rtc(&mut self, o: u32, v: u32) -> Result<(), &'static str> {
        if matches!(o, rtc_v2::CR | rtc_v2::TAMPCR) {
            self.sample_rtc();
        } else {
            self.sync_rtc(self.now);
        }
        let old = self.rtc_lines();
        let value = if o == rtc_v2::ISR {
            // RM0433 §46.6.4. ALRAF through TSF take two APB cycles to clear.
            let pending = self.rtc.registers.read(rtc_v2::ISR) & !v & 0xf00;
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
        self.rtc.registers.write(H7, o, value)?;
        self.update_rtc(old);
        Ok(())
    }
    pub(super) fn read_rtc(&mut self, o: u32) -> u32 {
        self.sync_rtc(self.now);
        self.rtc.registers.read(o)
    }
    pub(super) fn sync_rtc(&mut self, at: Tick) {
        let elapsed = at.0 - self.rtc.at;
        if elapsed == 0 {
            return;
        }
        self.rtc.at = at.0;
        let (hz, den) = self.rtc_rate();
        let old = self.rtc_lines();
        let mut changed = false;
        if hz != 0 {
            let total = u128::from(elapsed) * u128::from(hz) + u128::from(self.rtc.phase);
            self.rtc.phase = (total % u128::from(den)) as u64;
            let n = (total / u128::from(den)) as u64;
            if n != 0 {
                self.rtc.registers.advance_clock(n, !self.power.deep());
                changed = true;
            }
        }
        for (i, t) in self.rtc.clear.iter_mut().enumerate() {
            if t.is_some_and(|due| due <= at) {
                self.rtc.registers.clear_events(256 << i);
                *t = None;
                changed = true;
            }
        }
        if changed {
            self.update_rtc(old);
        }
    }
    fn update_rtc(&mut self, old: u32) {
        if self.lptim.configured() {
            self.lptim
                .rtc([self.rtc.registers.timer_triggers(); 2], Tick(self.rtc.at));
        }
        if self.rtc.registers.take_sram_protection() {
            self.rtc.sram_locked = true;
            // Reads return zero until the mass erase, so loads need no check of the lock.
            self.memory[6].fill(0);
        }
        let lines = self.rtc_lines();
        if lines != old {
            self.exti.internal(old, lines);
            self.lines_dirty = true;
            self.exti_lines_dirty = true;
        }
        self.schedule_rtc();
        self.route_signals();
    }
    pub(crate) fn schedule_rtc(&mut self) {
        let (hz, den) = self.rtc_rate();
        let shadow_clock = !self.power.deep();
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
        if let Some(n) = d.registers.next_cycles(shadow_clock) {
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
