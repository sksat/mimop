//! Prove a repeated thread-mode lap without touching live RAM or peripherals.
//! RM0433 ADC_CR and IWDG_KR. Only the last watchdog feed matters before
//! the original expiry. Neither the prescaler nor its phase is reloaded.
use super::*;
use mimop_core::bus::{AccessWidth, BusAccessor, BusError, CpuAccessMode};
use mimop_cortex_m::v7m::pmsav7::Access;
use std::collections::BTreeMap;

struct Lap<'a> {
    bus: &'a Stm32h743Bus,
    scs: &'a Scs,
    writes: BTreeMap<u32, u8>,
    now: Tick,
    observed: bool,
    reload: Option<u64>,
    rejected: bool,
}

impl Lap<'_> {
    fn permits(&self, a: u32, n: u32, access: Access) -> bool {
        self.scs
            .mpu()
            .is_none_or(|m| !m.enabled() || m.permits(a, n, access, true, false))
    }
    fn read(&mut self, a: u32, n: u32) -> Result<u32, BusError> {
        if a.is_multiple_of(n) && self.permits(a, n, Access::Read) {
            if a < crate::memory_map::SRAM1_BASE
                && let Some(mut v) = self.bus.peek(a, n as usize)
            {
                for i in 0..n {
                    if let Some(&b) = self.writes.get(&(a + i)) {
                        v = (v & !(255 << (8 * i))) | u32::from(b) << (8 * i);
                    }
                }
                return Ok(v);
            }
            // RM0433 IWDG_SR. The first update edge bounds the batch.
            if n == 4 && a == 0x5800_480c {
                let sr = self.bus.iwdg.read(mimop_stm32_common::ip::iwdg::SR);
                if sr != 0 {
                    self.observed = true;
                    return Ok(sr);
                }
            }
            if n == 4
                && matches!(a, 0x4002_2008 | 0x4002_2108 | 0x5802_6008)
                && let Some(v) = self.bus.peek_adc(a, 4, self.now)
                && v >> 31 != 0
            {
                self.observed = true;
                return Ok(v);
            }
        }
        self.rejected = true;
        Err(BusError::Unmapped { address: a })
    }
    fn write(&mut self, a: u32, n: u32, v: u32) -> Result<(), BusError> {
        if a.is_multiple_of(n) && self.permits(a, n, Access::Write) {
            if matches!(crate::memory_map::window(a, n), Some((1..=3, _))) {
                for i in 0..n {
                    self.writes.insert(a + i, (v >> (8 * i)) as u8);
                }
                return Ok(());
            }
            if n == 4 && a == 0x5800_4800 && self.bus.repeatable_reload(v) {
                self.reload = Some(self.now.0);
                self.observed = true;
                return Ok(());
            }
        }
        self.rejected = true;
        Err(BusError::Unmapped { address: a })
    }
}
impl BusAccessor<()> for Lap<'_> {
    fn read8(&mut self, _: &(), a: u32) -> Result<u8, BusError> {
        self.read(a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, _: &(), a: u32) -> Result<u16, BusError> {
        self.read(a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, _: &(), a: u32) -> Result<u32, BusError> {
        self.read(a, 4)
    }
    fn write8(&mut self, _: &(), a: u32, v: u8) -> Result<(), BusError> {
        self.write(a, 1, v.into())
    }
    fn write16(&mut self, _: &(), a: u32, v: u16) -> Result<(), BusError> {
        self.write(a, 2, v.into())
    }
    fn write32(&mut self, _: &(), a: u32, v: u32) -> Result<(), BusError> {
        self.write(a, 4, v)
    }
    fn fetch16_fast(&self, _: &(), a: u32) -> Option<u16> {
        if a.wrapping_sub(crate::memory_map::FLASH_BASE) >= crate::memory_map::FLASH_SIZE
            || !self.permits(a, 2, Access::Execute)
        {
            return None;
        }
        self.bus.fetch16_fast(&(), a)
    }
    fn fetch16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.rejected = true;
        Err(BusError::Unmapped { address })
    }
    fn set_access_mode(&mut self, _: CpuAccessMode) -> CpuAccessMode {
        self.rejected = true;
        CpuAccessMode::Current
    }
    fn read_exclusive(&mut self, _: &(), address: u32, _: AccessWidth) -> Result<u32, BusError> {
        self.rejected = true;
        Err(BusError::Unmapped { address })
    }
    fn write_exclusive(
        &mut self,
        _: &(),
        address: u32,
        _: AccessWidth,
        _: u32,
    ) -> Result<bool, BusError> {
        self.rejected = true;
        Err(BusError::Unmapped { address })
    }
}

impl Stm32h743System {
    #[cold]
    pub(super) fn skip_laps(&mut self, end: Tick) {
        if self.cpu.mode() != ExecMode::Thread
            || self.cpu.control() & 1 != 0
            || self.scs.any_pending()
            || self.bus.iwdg.expired
            || self.bus.wwdg.expired
            || self.bus.attention_pending()
            || self.bus.lines_dirty
            || self.bus.flash_attention()
            || self.halt.is_some()
            || self.scs.has_control_request()
            || end.0.saturating_sub(self.tick.0) < 128
        {
            return;
        }
        let mut sim = self.cpu.clone();
        let mut lap = Lap {
            bus: &self.bus,
            scs: &self.scs,
            writes: BTreeMap::new(),
            now: self.tick,
            observed: false,
            reload: None,
            rejected: false,
        };
        self.path_counters.poll_proof_attempts += 1;
        for period in 1..=512.min(end.0 - self.tick.0) {
            lap.now = Tick(self.tick.0 + period - 1);
            let Some(hw) = lap.fetch16_fast(&(), sim.pc()) else {
                return;
            };
            let result = crate::cpu::execute::execute_one_cached_classified::<false, _, _, _>(
                &mut sim,
                &mut lap,
                &(),
                &mut (),
                &mut self.cache,
                &mut DirectFetch,
                &mut FusedState::new(),
            );
            // CPSIE/CPSID cannot expose a pending interrupt in this window.
            if result.is_fault()
                || result.flags().has(InsnFlags::EXIT) && !matches!(hw, 0xb662 | 0xb672)
                || lap.rejected
                || sim.mode() != ExecMode::Thread
                || sim.wfe_requested
                || sim.wfi_requested
                || sim.sev_requested
            {
                return;
            }
            // The next iteration must see the identical machine, including
            // temporary stack slots. D2 RAM cannot be read or written here.
            if sim == self.cpu && lap.observed {
                if !lap
                    .writes
                    .iter()
                    .all(|(&a, &v)| self.bus.peek(a, 1) == Some(v.into()))
                {
                    return;
                }
                let skipped = (end.0 - self.tick.0) / period * period;
                if let Some(last) = lap.reload {
                    self.bus.repeat_reload_at(last + (skipped - period));
                }
                self.tick.0 += skipped;
                self.executed += skipped;
                self.path_counters.poll_ff_ticks += skipped;
                self.path_counters.batched_ticks += skipped;
                return;
            }
        }
    }
}
