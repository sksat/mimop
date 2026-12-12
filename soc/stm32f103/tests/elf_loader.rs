use essiun_stm32f103::{elf::ElfError, system::Stm32f103System as System};

const INITIAL_SP: u32 = 0x2000_5000;
const INVALID_SEGMENT: u32 = 0x0800_fffc;

#[path = "../../stm32-mainline/tests/support/elf_loader.rs"]
mod elf_loader;
