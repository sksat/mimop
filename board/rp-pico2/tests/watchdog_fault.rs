use essiun_core::board_io::BoardInput;
use essiun_core::fault::Fault;
use essiun_core::time::Tick;
use essiun_rp_common::write_kind::WriteKind;
use essiun_rp_pico2::Pico2System;
use essiun_rp2350::system::CpuCore;

fn arm_pc(board: &Pico2System, core: usize) -> (u32, u32) {
    let state = if core == 0 {
        &board.soc().core0
    } else {
        &board.soc().core1
    };
    let CpuCore::Arm(cpu) = state else {
        panic!("expected Arm core")
    };
    (cpu.reg.pc(), cpu.reg.r[0])
}

#[test]
fn selected_watchdog_domains_restart_cores_and_retain_sram() {
    let Some(elf) =
        essiun_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio")
    else {
        return;
    };
    let mut board = Pico2System::new();
    let entry = board.soc_mut().load_elf(&elf).unwrap().entry_point;
    board.soc_mut().current_tick = Tick(123);
    board.soc_mut().bus.sram_mut().write8(0x2000_0200, 0x5a);
    board
        .soc_mut()
        .periph
        .sysctrl
        .watchdog
        .set_scratch(0, 0x1234_5678);
    if let CpuCore::Arm(cpu) = &mut board.soc_mut().core0 {
        cpu.reg.set_pc(0x2000_0300);
        cpu.reg.r[0] = 0xdead_beef;
    }
    board.soc_mut().launch_core1(0x2000_0401, 0x2008_0000, 0);
    if let CpuCore::Arm(cpu) = &mut board.soc_mut().core1 {
        cpu.reg.r[0] = 0xcafe_babe;
    }
    board
        .soc_mut()
        .periph
        .sysctrl
        .psm
        .write(8, 0x01ff_fff3, WriteKind::Normal);
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    let soc = board.soc();
    assert_eq!(soc.current_tick, Tick(123));
    assert_eq!(soc.periph.sysctrl.watchdog.read(8, 123) & 1, 1);
    assert_eq!(arm_pc(&board, 0), (entry, 0));
    assert!(!soc.core1_is_running());
    assert_eq!(arm_pc(&board, 1).1, 0);
    assert_eq!(soc.bus.sram().read8(0x2000_0200), Some(0x5a));
    assert_eq!(soc.periph.sysctrl.watchdog.scratch(0), 0x1234_5678);
}

#[test]
fn unselected_watchdog_domains_leave_cores_running() {
    let mut board = Pico2System::new();
    if let CpuCore::Arm(cpu) = &mut board.soc_mut().core0 {
        cpu.reg.set_pc(0x2000_0300);
        cpu.reg.r[0] = 0xdead_beef;
    }
    board.soc_mut().launch_core1(0x2000_0401, 0x2008_0000, 0);
    let core1 = arm_pc(&board, 1);
    board.inject_fault(&Fault::WatchdogReset).unwrap();
    let soc = board.soc();
    assert_eq!(soc.periph.sysctrl.watchdog.read(8, 0) & 1, 1);
    assert_eq!(arm_pc(&board, 0), (0x2000_0300, 0xdead_beef));
    assert!(soc.core1_is_running());
    assert_eq!(arm_pc(&board, 1), core1);
}
