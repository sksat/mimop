use super::{PC, program};
use essiun_core::debug::DebugTarget;
#[test]
fn registers() {
    let mut s = program(&[0xbf00]);
    assert_eq!(s.register_count(), 96);
    for (id, v, want) in [
        (64, 42, 42),
        (95, 11, 11),
        (33, u32::MAX, 0xf7c0009f),
        (20, 128, 128),
        (21, 1, 1),
        (22, 255, 7),
        (15, PC + 1, PC),
    ] {
        assert!(s.write_register(0, id, v));
        assert_eq!(s.read_register(0, id), Some(want));
    }
}
