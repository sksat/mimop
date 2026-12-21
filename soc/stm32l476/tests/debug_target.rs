mod common;
use common::program;
const PC: u32 = 0x080001a0;
const FLASH_END: u32 = 0x080fffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[path = "../../tests/fpu_registers.rs"]
mod fpu;
