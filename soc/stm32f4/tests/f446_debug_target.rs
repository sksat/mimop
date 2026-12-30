#[allow(dead_code)]
#[path = "f446_support/mod.rs"]
mod support;
use support::machine as program;
const PC: u32 = 0x08000200;
const FLASH_END: u32 = 0x0807ffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[path = "../../tests/fpu_registers.rs"]
mod fpu;
