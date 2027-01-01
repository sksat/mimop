// Each board includes this with its type as `Dut`.
use mimop::{Board, board::BoardInput};

/// Vectors and `b .` in one segment at the flash base.
fn endless_loop() -> Vec<u8> {
    let image = [0x2000_1000u32, 0x0800_0009, 0xe7fe_e7fe];
    let size = 4 * image.len() as u32;
    let mut elf = vec![0x7f, b'E', b'L', b'F', 1, 1, 1];
    elf.resize(16, 0);
    for words in [
        &[40 << 16 | 2, 1, 0x0800_0009, 52, 0, 0x0500_0000][..],
        &[32 << 16 | 52, 40 << 16 | 1, 0],
        &[1, 84, 0x0800_0000, 0x0800_0000, size, size, 5, 4],
        &image,
    ] {
        elf.extend(words.iter().flat_map(|w: &u32| w.to_le_bytes()));
    }
    elf
}

#[test]
fn the_cable_outlives_a_reset_and_new_firmware() {
    let mut board = Dut::new();
    board.can().unwrap().connect(0).unwrap();
    board.load_elf(&endless_loop()).unwrap();
    assert!(board.can().unwrap().connect(0).is_err());
    board.soc_mut().reset().unwrap();
    assert!(board.can().unwrap().connect(0).is_err());
}
