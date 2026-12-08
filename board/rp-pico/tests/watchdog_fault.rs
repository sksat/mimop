use essiun_core::board_io::BoardInput;
use essiun_core::fault::Fault;
use essiun_core::time::Tick;
use essiun_rp_common::write_kind::WriteKind;
use essiun_rp_pico::PicoSystem;

#[test]
fn selected_watchdog_domains_restart_cores_and_retain_sram() {
    let mut board = PicoSystem::new();
    board.soc_mut().set_boot_params(0x2000_0100, 0x2004_1000, 0);
    board.soc_mut().current_tick = Tick(123);
    board.soc_mut().bus.sram_mut().write8(0x2000_0200, 0x5a);
    board.soc_mut().periph.watchdog.set_scratch(0, 0x1234_5678);
    board.soc_mut().core0.cpu.pc = 0x2000_0300;
    board.soc_mut().core0.cpu.r[0] = 0xdead_beef;
    board.soc_mut().launch_core1(0x2000_0401, 0x2004_0000, 0);
    board.soc_mut().core1.cpu.r[0] = 0xcafe_babe;
    board
        .soc_mut()
        .periph
        .psm
        .write(8, 0x1fffc, WriteKind::Normal);
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    let soc = board.soc();
    assert_eq!(soc.current_tick, Tick(123));
    assert_eq!(soc.periph.watchdog.read(8, 123) & 1, 1);
    assert_eq!(soc.core0.cpu.pc, 0x2000_0100);
    assert_eq!(soc.core0.cpu.r[0], 0);
    assert!(!soc.core1.is_running());
    assert_eq!(soc.core1.cpu.r[0], 0);
    assert_eq!(soc.bus.sram().read8(0x2000_0200), Some(0x5a));
    assert_eq!(soc.periph.watchdog.scratch(0), 0x1234_5678);
}

#[test]
fn unselected_watchdog_domains_leave_cores_running() {
    let mut board = PicoSystem::new();
    board.soc_mut().set_boot_params(0x2000_0100, 0x2004_1000, 0);
    board.soc_mut().core0.cpu.pc = 0x2000_0300;
    board.soc_mut().core0.cpu.r[0] = 0xdead_beef;
    board.soc_mut().launch_core1(0x2000_0401, 0x2004_0000, 0);
    let core1_pc = board.soc().core1.cpu.pc;
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    let soc = board.soc();
    assert_eq!(soc.periph.watchdog.read(8, 0) & 1, 1);
    assert_eq!(soc.core0.cpu.pc, 0x2000_0300);
    assert_eq!(soc.core0.cpu.r[0], 0xdead_beef);
    assert!(soc.core1.is_running());
    assert_eq!(soc.core1.cpu.pc, core1_pc);
}
