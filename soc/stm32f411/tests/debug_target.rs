#[path = "common/program.rs"]
mod common;
use common::program;
const PC: u32 = 0x08000008;
const FLASH_END: u32 = 0x0807ffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[path = "../../tests/fpu_registers.rs"]
mod fpu;
#[test]
fn probe_cpuid() {
    use essiun_core::debug::DebugTarget;
    let mut s = program(&[0xbf00]);
    let mut b = [0; 4];
    assert_eq!(s.read_memory_mut(0xe000ed00, &mut b), 4);
    assert_eq!(u32::from_le_bytes(b), 0x410fc241);
}
