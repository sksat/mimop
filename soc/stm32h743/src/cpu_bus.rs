use crate::bus::Stm32h743Bus;

/// CPU memory view with PPB and no bit-band aliases.
pub type CpuBus<'a> = mimop_cortex_m::v7m::cpu_bus::CpuBus<'a, Stm32h743Bus>;

// Busy or faulty words, the last halfword and executable RAM
// use the normal split fetch so the second halfword can fault independently.
type BatchBus<'a, const CHECK: bool, P, const FLASH: bool, const SYNC_FROM: u32> =
    mimop_cortex_m::v7m::cpu_bus::CpuView<'a, Stm32h743Bus, CHECK, P, FLASH, SYNC_FROM>;
pub(crate) struct FlashFetch;
impl<
    const CHECK: bool,
    P: Copy + Into<mimop_cortex_m::v7m::cpu_bus::AccessContext>,
    const FLASH: bool,
    const SYNC_FROM: u32,
> mimop_cortex_m::v7m::fetch_policy::FetchPolicy<(), BatchBus<'_, CHECK, P, FLASH, SYNC_FROM>>
    for FlashFetch
{
    fn word(
        &mut self,
        bus: &BatchBus<'_, CHECK, P, FLASH, SYNC_FROM>,
        _: &(),
        addr: u32,
    ) -> Option<u32> {
        if FLASH && bus.bus.caches.is_some()
            || addr & 1 != 0
            || CHECK && !bus.fetch_permitted(addr)
            || FLASH && !bus.bus.flash_fetch_ready(addr)
        {
            return None;
        }
        bus.bus.flash_word(addr)
    }
    fn halfword(
        &mut self,
        bus: &BatchBus<'_, CHECK, P, FLASH, SYNC_FROM>,
        ctx: &(),
        addr: u32,
    ) -> Option<u16> {
        use mimop::bus::BusAccessor;
        bus.fetch16_fast(ctx, addr)
    }
}

#[cfg(test)]
#[path = "../../stm32-common/tests/support/sram.rs"]
mod sram;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_map as m;
    use crate::scs::Scs;

    #[test]
    fn multiword_sram_matches_scalar_transfers() {
        let mut bus = Stm32h743Bus::new(None, false);
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        sram::check(&mut cpu, m::DTCM_BASE, 128 * 1024);
        sram::check(&mut cpu, m::AXI_SRAM_BASE, 512 * 1024);
        use mimop::bus::BusAccessor;
        use mimop_cortex_m::v7m::cpu_bus::CpuView;
        let mut cpu = CpuView::<_, false, _>::new(&mut bus, &mut scs, true);
        assert!(!cpu.write_words_fast(&(), m::AXI_SRAM_BASE, &[1, 2]));
        assert!(cpu.write_words_fast(&(), m::DTCM_BASE, &[1, 2]));
    }
}
