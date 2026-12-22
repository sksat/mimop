use crate::bus::Stm32h743Bus;

/// CPU memory view with PPB and no bit-band aliases.
pub type CpuBus<'a> = essiun_stm32_mainline::cpu_bus::CpuBus<'a, Stm32h743Bus>;

// Flash reads are side-effect free. The last halfword and executable RAM
// use the normal split fetch so the second halfword can fault independently.
type BatchBus<'a, const CHECK: bool, P> =
    essiun_stm32_mainline::cpu_bus::CpuView<'a, Stm32h743Bus, CHECK, P>;
pub(crate) struct FlashFetch;
impl<const CHECK: bool, P: Copy + Into<essiun_stm32_mainline::cpu_bus::AccessContext>>
    essiun_cortex_m::mainline::fetch_policy::FetchPolicy<(), BatchBus<'_, CHECK, P>>
    for FlashFetch
{
    fn word(&mut self, bus: &BatchBus<'_, CHECK, P>, _: &(), addr: u32) -> Option<u32> {
        if addr & 1 != 0 || (CHECK && !bus.fetch_permitted(addr)) {
            return None;
        }
        bus.bus.flash_word(addr)
    }
    fn halfword(&mut self, bus: &BatchBus<'_, CHECK, P>, ctx: &(), addr: u32) -> Option<u16> {
        use essiun_core::bus::BusAccessor;
        bus.fetch16_fast(ctx, addr)
    }
}

#[cfg(test)]
#[path = "../../stm32-mainline/tests/support/sram.rs"]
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
        use essiun_core::bus::BusAccessor;
        use essiun_stm32_mainline::cpu_bus::CpuView;
        let mut cpu = CpuView::<_, false, _>::new(&mut bus, &mut scs, true);
        assert!(!cpu.write_words_fast(&(), m::AXI_SRAM_BASE, &[1, 2]));
        assert!(cpu.write_words_fast(&(), m::DTCM_BASE, &[1, 2]));
    }
}
