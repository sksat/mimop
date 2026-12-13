//! ELF32 little-endian ARM loader.
use crate::bus::Stm32l476Bus;
pub use essiun_stm32_mainline::elf::{ElfError, ElfLoadResult};

impl essiun_stm32_mainline::elf::ElfTarget for Stm32l476Bus {
    fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.load_flash(offset, bytes);
    }

    fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.load_sram(offset, bytes);
    }
}

/// Load ARM ELF segments and inspect boot vectors.
pub fn load_elf(bus: &mut Stm32l476Bus, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    essiun_stm32_mainline::elf::load_elf(bus, data)
}
