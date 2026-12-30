use crate::bus::Stm32f411Bus;

/// CPU memory view with PPB and bit-band mapping.
pub type CpuBus<'a> = mimop_cortex_m::mainline::cpu_bus::CpuBus<'a, Stm32f411Bus>;

#[cfg(test)]
#[path = "../../stm32-common/tests/support/sram.rs"]
pub(crate) mod sram;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_map as m;
    use crate::scs::Scs;
    use mimop_core::{bus::BusAccessor, time::Tick};

    #[test]
    fn architectural_sysreg_read_keeps_batch_bookkeeping_clear() {
        let mut bus = Stm32f411Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, false);
        cpu_bus.tick = Tick(7);
        assert_eq!(cpu_bus.read_sysreg32(&(), 0xe000_ef34), Ok(0xc000_0000));
        assert!(!cpu_bus.touched_scs);
        assert!(!cpu_bus.touched_mmio);
    }

    #[test]
    fn multiword_sram_matches_scalar_transfers() {
        let mut bus = Stm32f411Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        sram::check(&mut cpu, m::SRAM_BASE, m::SRAM_SIZE);
    }
}
