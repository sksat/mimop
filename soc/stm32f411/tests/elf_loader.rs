use essiun_stm32f411::{elf::ElfError, system::Stm32f411System as System};

const INITIAL_SP: u32 = 0x2002_0000;
const INVALID_SEGMENT: u32 = 0x6000_0000;

#[path = "../../stm32-mainline/tests/support/elf_loader.rs"]
mod elf_loader;
