//! ELF32 little-endian ARM loader.
use crate::bus::Stm32h743Bus;
pub use mimop_cortex_m::mainline::elf::{ElfError, ElfLoadResult};

/// Load ARM ELF segments and inspect boot vectors.
pub fn load_elf(bus: &mut Stm32h743Bus, data: &[u8]) -> Result<ElfLoadResult, ElfError> {
    let image = mimop_cortex_m::mainline::elf::load_elf(bus, data)?;
    // Erased flash also has bit 0 set, so a Thumb check alone admits RAM-only images.
    if image.initial_sp == u32::MAX || image.entry == u32::MAX - 1 {
        return Err(ElfError::Reset("erased flash boot vectors".into()));
    }
    Ok(image)
}
