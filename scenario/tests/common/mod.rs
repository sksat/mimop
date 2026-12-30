use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_rp_pico::PicoSystem;

pub fn pico() -> PicoSystem {
    let mut board = PicoSystem::new();
    let pc = 0x2000_0000u32;
    let code = [
        0x4804u16, 0x2104, 0x6842, 0x420a, 0xd0fc, 0x4903, 0x6241, 0x6141, 0xe7f8, 0x46c0,
    ];
    for (i, word) in code.iter().enumerate() {
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + (i as u32) * 2, &word.to_le_bytes());
    }
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc + 20, &0xd000_0000u32.to_le_bytes());
    board
        .soc_mut()
        .bus
        .sram_mut()
        .load(pc + 24, &(1u32 << 25).to_le_bytes());
    board.soc_mut().core0.cpu.pc = pc;
    let gpio25_ctrl = 0x4001_4000 + 25 * 8 + 4;
    board.soc_mut().periph.io_bank0.write(gpio25_ctrl, 5); // FUNCSEL = SIO
    board
}
#[allow(dead_code)]
pub fn uno() -> ArduinoUnoSystem {
    let mut board = ArduinoUnoSystem::new();
    let code = [0xe200u16, 0xb904, 0xb119, 0xff12, 0xcffe, 0xb905, 0xcffc];
    for (i, word) in code.iter().enumerate() {
        board.soc_mut().load_flash(i * 2, &word.to_le_bytes());
    }
    board
}
