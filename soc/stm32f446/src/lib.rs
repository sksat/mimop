//! STM32F446RE integration of the shared STM32F4 machine.
pub mod chip;
mod lenient_reset_values;
pub mod nvic;
pub mod rcc;
pub mod silicon_map;

pub use essiun_stm32f411::{
    adc, cpu, dma, elf, exti, flash_interface, gpio, i2c, memory_map, sleep, spi, syscfg, tim,
    usart,
};
pub use {
    bus::Stm32f446Bus, chip::Stm32f446, snapshot::Stm32f446Snapshot, state::Stm32f446State,
    system::Stm32f446System,
};

/// Executable STM32F446 machine.
pub mod system {
    pub type Stm32f446System = essiun_stm32f411::system::Stm32f4System<crate::Stm32f446>;
}
/// Memory bus and GPIO edge events.
pub mod bus {
    pub use essiun_stm32f411::bus::PadEdge;
    pub type Stm32f446Bus = essiun_stm32f411::bus::Stm32f4Bus<crate::Stm32f446>;
}
/// Observable CPU and peripheral state.
pub mod snapshot {
    pub use essiun_stm32f411::snapshot::{CpuSnapshot, GpioSnapshot, RccSnapshot, UsartSnapshot};
    pub type Stm32f446Snapshot = essiun_stm32f411::snapshot::Stm32f4Snapshot<crate::Stm32f446>;
    pub type ScsSnapshot = essiun_stm32f411::snapshot::F4ScsSnapshot<crate::nvic::Stm32f446Irqs>;
}
/// Cortex-M4 system control space.
pub mod scs {
    pub type Scs = essiun_stm32_mainline::scs::Scs<crate::Stm32f446>;
}
/// Versioned STM32F446 saved state.
pub mod state {
    pub const STM32F446_STATE_SCHEMA_VERSION: u32 = 4;
    pub type Stm32f446State = essiun_stm32f411::state::Stm32f4State<crate::Stm32f446>;
}
/// Debug identification and freeze registers.
pub mod dbgmcu {
    pub use essiun_stm32f411::dbgmcu::reg;
    pub type Dbgmcu = essiun_stm32f411::dbgmcu::F4Dbgmcu<crate::Stm32f446>;
}
/// Power control and over-drive status.
pub mod pwr {
    pub type Pwr = essiun_stm32f411::pwr::F4Pwr<crate::Stm32f446>;
}
/// GPIO alternate-function signals.
pub mod af {
    pub use essiun_stm32f411::af::Signal;
}

#[cfg(test)]
#[path = "../../stm32-mainline/tests/support/sram.rs"]
mod sram;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chip::F4Chip;
    use crate::memory_map as m;
    use crate::scs::Scs;
    use essiun_stm32_mainline::cpu_bus::CpuBus;

    #[test]
    fn multiword_sram_matches_scalar_transfers() {
        let mut bus = Stm32f446Bus::new(None);
        let mut scs = Scs::new();
        let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
        sram::check(&mut cpu, m::SRAM_BASE, Stm32f446::SRAM_SIZE);
    }
}
