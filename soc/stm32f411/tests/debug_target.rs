#[path = "common/program.rs"]
mod common;
use common::program;
const PC: u32 = 0x08000008;
const FLASH_END: u32 = 0x0807ffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[path = "../../tests/fpu_registers.rs"]
mod fpu;
