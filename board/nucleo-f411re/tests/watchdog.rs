use mimop_core::{board::BoardSystem, time::Tick};
use mimop_nucleo_f411re::NucleoF411reSystem;

#[test]
fn firmware_observes_both_watchdog_resets() {
    let Some(elf) = mimop_testkit::firmware::build_m4_c(env!("CARGO_MANIFEST_DIR"), "watchdog")
    else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(100_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    assert_eq!(board.soc_mut().cpu_read32(0x2000_0000).unwrap(), 3);
}
