mod common;
use common::*;
#[test]
fn reset_gate_and_alias() {
    let mut b = bus();
    let g = 0x58020000;
    w(&mut b, g, 0);
    assert_eq!(r(&mut b, g), 0);
    w(&mut b, R + 0x140, 0x7ff);
    for i in 0..11 {
        let a = g + i * 1024;
        assert_eq!(
            [0, 8, 12].map(|o| r(&mut b, a + o)),
            match i {
                0 => [0xabffffff, 0xc000000, 0x64000000],
                1 => [0xfffffebf, 192, 256],
                _ => [u32::MAX, 0, 0],
            }
        );
    }
    w(&mut b, g, 1);
    w(&mut b, g + 24, 1);
    assert_eq!(r(&mut b, g + 20), 1);
    w(&mut b, R + 0x88, 1);
    assert_eq!(r(&mut b, g), 0);
    w(&mut b, R + 0x88, 0);
    assert_eq!(r(&mut b, g), 0xabffffff);
}
