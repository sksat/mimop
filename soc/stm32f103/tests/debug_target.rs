mod common;
use common::program;
use essiun_core::debug::DebugTarget;
const PC: u32 = 0x08000100;
const FLASH_END: u32 = 0x0800ffff;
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
        (20, 128, 128),
        (21, 1, 1),
        (22, 255, 3),
        (15, PC + 1, PC),
    ] {
        assert!(s.write_register(0, id, v));
        assert_eq!(s.read_register(0, id), Some(want));
    }
}
const REGISTER_BYTES: usize = 92;
#[path = "../../tests/register_packet.rs"]
mod rsp;
