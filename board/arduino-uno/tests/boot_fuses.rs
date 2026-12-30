use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_core::board::BoardSystem;

#[test]
fn hex_preserves_boot_fuses() {
    let mut b = ArduinoUnoSystem::new();
    b.soc_mut().flash_controller.fuses.high = 0xde;
    let image = b":027E0000FFCFB2\n:00000001FF\n";
    assert_eq!(b.load_firmware(image).unwrap().entry_point, 0x7e00);
    assert!(b.step_one());
    assert_eq!(b.soc().cpu.pc, 0x3f00);
}
