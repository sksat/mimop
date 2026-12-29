use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_core::board::BoardSystem;
use mimop_core::board_io::BoardInput;
use mimop_core::fault::Fault;
use mimop_core::time::Tick;

#[test]
fn watchdog_fault_sets_wdrf_and_retains_registers_and_tick() {
    let mut board = ArduinoUnoSystem::new();
    board.soc_mut().current_tick = Tick(123);
    board.soc_mut().cpu.r[7] = 0x5a;
    let before = board.current_tick();
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    assert_ne!(board.soc().wdt.mcusr() & (1 << 3), 0);
    assert_eq!(board.soc().cpu.r[7], 0x5a);
    assert!(board.current_tick() >= before);
}
