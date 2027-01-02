//! STM32F446RE integration of the shared STM32F4 machine.
mod chip;
mod lenient_reset_values;
pub mod nvic;
pub(crate) mod pin_functions;
pub mod rcc;
pub mod silicon_map;

pub use chip::Stm32f446;
pub type Stm32f446System = crate::system::Stm32f4System<Stm32f446>;
pub type Stm32f446Bus = crate::bus::Stm32f4Bus<Stm32f446>;
pub type Stm32f446Snapshot = crate::snapshot::Stm32f4Snapshot<Stm32f446>;

/// Versioned STM32F446 saved state.
pub mod state {
    pub const STM32F446_STATE_SCHEMA_VERSION: u32 = 25;
    pub type Stm32f446State = crate::state::Stm32f4State<crate::f446::Stm32f446>;
}
/// Debug identification and freeze registers.
pub mod dbgmcu {
    pub use crate::dbgmcu::reg;
    pub type Dbgmcu = crate::dbgmcu::F4Dbgmcu<crate::f446::Stm32f446>;
}
/// Power control and over-drive status.
pub mod pwr {
    pub type Pwr = crate::pwr::F4Pwr<crate::f446::Stm32f446>;
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_map as m;
    use crate::{chip::F4Chip, cpu_bus::sram};
    use mimop_cortex_m::v7m::cpu_bus::CpuBus;
    use mimop_cortex_m::v7m::scs::Scs;

    #[test]
    fn multiword_sram_matches_scalar_transfers() {
        let mut bus = Stm32f446Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        sram::check(&mut cpu, m::SRAM_BASE, Stm32f446::SRAM_SIZE);
    }
}
