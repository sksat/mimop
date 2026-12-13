use crate::bus::Stm32h743Bus;

/// CPU memory view with PPB and no bit-band aliases.
pub type CpuBus<'a> = essiun_stm32_mainline::cpu_bus::CpuBus<'a, Stm32h743Bus>;

// Flash reads are side-effect free. The last halfword and executable RAM
// use the normal split fetch so the second halfword can fault independently.
pub(crate) struct FlashFetch;
impl essiun_cortex_m::mainline::fetch_policy::FetchPolicy<(), CpuBus<'_>> for FlashFetch {
    fn word(&mut self, bus: &CpuBus<'_>, _: &(), addr: u32) -> Option<u32> {
        if addr & 1 != 0 {
            return None;
        }
        bus.bus.flash_word(addr)
    }
    fn halfword(&mut self, bus: &CpuBus<'_>, ctx: &(), addr: u32) -> Option<u16> {
        use essiun_core::bus::BusAccessor;
        bus.fetch16_fast(ctx, addr)
    }
}
