use mimop_core::board_io::BoardInput;
use mimop_core::state::SaveState;
use mimop_nucleo_h743zi2::NucleoH753ziSystem;
use mimop_stm32h743::bus::RamError;

#[test]
fn injected_error_reaches_nvic_and_survives_snapshot() {
    let mut b = NucleoH753ziSystem::new();
    b.soc_mut()
        .bus_mut()
        .load_flash(0, &[0, 0, 1, 32, 9, 0, 0, 8, 0xfe, 0xe7]);
    b.reset().unwrap();
    b.soc_mut().cpu_write32(0x52009020, 36).unwrap();
    assert!(b.report_ram_error(0x24000010, RamError::Single));
    let bytes = b.save_state().unwrap();
    let mut copy = NucleoH753ziSystem::new();
    copy.restore_state(&bytes).unwrap();
    let s = copy.soc_mut();
    s.step_one();
    assert_eq!(s.cpu_read32(0x52009028).unwrap(), 2);
    assert_ne!(s.cpu_read32(0xe000e210).unwrap() & (1 << 17), 0);
    copy.reset().unwrap();
    assert_eq!(copy.soc_mut().cpu_read32(0x52009024).unwrap(), 0);
}
