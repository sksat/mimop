mod common;
use common::program;
use mimop_core::debug::DebugTarget;
const PC: u32 = 0x08000100;
const FLASH_END: u32 = 0x0801ffff;
#[path = "../../tests/debug_contract.rs"]
mod contract;
#[test]
fn registers() {
    let mut s = program(&[0xbf00]);
    assert_eq!(s.register_count(), 23);
    for id in [33, 64, 95] {
        assert_eq!(s.read_register(0, id), None);
        assert!(!s.write_register(0, id, 42));
    }
    for (id, v, want) in [
        (19, 1, 1),
        (20, 128, 0),
        (21, 1, 0),
        (22, 255, 3),
        (15, PC + 1, PC),
    ] {
        assert!(s.write_register(0, id, v));
        assert_eq!(s.read_register(0, id), Some(want));
    }
}
const REGISTER_BYTES: usize = 84;
#[path = "../../tests/register_packet.rs"]
mod rsp;
#[test]
fn peripheral_writes_inside_peek_window() {
    let mut s = program(&[0xe7fe]);
    // RCC_IOPENR.GPIOAEN, then a byte write to GPIOA_ODR.
    assert_eq!(s.write_memory(0x4002_1034, &1u32.to_le_bytes()), 4);
    assert_eq!(s.write_memory(0x5000_0014, &[0xa5]), 1);
    let mut b = [0; 4];
    assert_eq!(s.read_memory_mut(0x5000_0014, &mut b), 4);
    assert_eq!(b[0], 0xa5);
}

#[test]
fn bkpt_without_debugger_enters_hardfault() {
    let mut s = program(&[0xbe00]);
    s.step_one();
    assert_eq!(s.cpu().ipsr, 3);
    assert_eq!(s.peek(s.cpu().sp() + 24, 4), Some(PC));
}
