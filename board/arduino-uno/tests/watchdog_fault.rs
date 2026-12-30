use mimop::board::Board;
use mimop::board_io::BoardInput;
use mimop::fault::Fault;
use mimop::time::Tick;
use mimop_arduino_uno::ArduinoUno;

#[test]
fn watchdog_fault_sets_wdrf_and_retains_registers_and_tick() {
    let mut board = ArduinoUno::new();
    board.soc_mut().current_tick = Tick(123);
    board.soc_mut().cpu.r[7] = 0x5a;
    let before = board.current_tick();
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    assert_ne!(board.soc().wdt.mcusr() & (1 << 3), 0);
    assert_eq!(board.soc().cpu.r[7], 0x5a);
    assert!(board.current_tick() >= before);
}
