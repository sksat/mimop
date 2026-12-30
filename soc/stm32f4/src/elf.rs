//! ELF32 little-endian ARM loader.
use crate::bus::Stm32f4Bus;
use crate::chip::F4Chip;
pub use mimop_cortex_m::mainline::elf::{ElfError, ElfLoadResult};

impl<C: F4Chip> mimop_cortex_m::mainline::elf::ElfTarget for Stm32f4Bus<C> {
    fn flash_offset(addr: u32, end: u32) -> Option<usize> {
        mimop_stm32_common::elf::flash_offset::<Self>(addr, end)
    }
    fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.load_flash(offset, bytes);
    }

    fn load_sram(&mut self, offset: usize, bytes: &[u8]) {
        self.load_sram(offset, bytes);
    }
}

/// Load ARM ELF segments and inspect boot vectors.
pub fn load_elf<C: F4Chip>(
    bus: &mut Stm32f4Bus<C>,
    data: &[u8],
) -> Result<ElfLoadResult, ElfError> {
    mimop_cortex_m::mainline::elf::load_elf(bus, data)
}
