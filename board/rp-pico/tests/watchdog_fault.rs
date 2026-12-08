use essiun_core::board::BoardSystem;
use essiun_core::board_io::BoardInput;
use essiun_core::fault::Fault;
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;

#[test]
fn watchdog_fault_uses_timer_cause_and_retains_sram_and_tick() {
    let mut board = PicoSystem::new();
    board.soc_mut().current_tick = Tick(123);
    board.soc_mut().bus.sram_mut().write8(0x2000_0100, 0x5a);
    board.soc_mut().periph.watchdog.set_scratch(0, 0x1234_5678);
    let before = board.current_tick();
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    assert_eq!(
        board.soc().periph.watchdog.read(8, board.current_tick().0),
        1
    );
    assert_eq!(board.soc().bus.sram().read8(0x2000_0100), Some(0x5a));
    assert_eq!(board.soc().periph.watchdog.scratch(0), 0x1234_5678);
    assert!(board.current_tick() >= before);
}
