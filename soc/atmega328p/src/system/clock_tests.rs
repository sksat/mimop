use super::*;

// DS40002061B §§9.11–9.12.2, Table 9-17.
#[test]
fn protected_divider() {
    for delay in 0..=5 {
        let mut s = Atmega328pSystem::new();
        s.load_flash(0, &[0, 0x93, 0x61, 0, 0x10, 0x93, 0x61, 0]);
        s.cpu.r[16] = 128;
        s.cpu.r[17] = 3;
        s.step_one();
        assert_eq!(s.io_view(0x61), 128);
        let mut s = s.fork().unwrap();
        s.current_tick.0 += delay;
        s.step_one();
        assert_eq!(
            s.sys_clk_hz(),
            if delay <= 2 { 2_000_000 } else { 16_000_000 }
        );
        assert_eq!(s.io_view(0x61), if delay <= 2 { 3 } else { 0 });
    }
}

// DS40002061B Tables 9-4, 9-6, 9-12, 9-14 and §11.3.
#[test]
fn oscillator_reset_release() {
    for (low, hz, delay) in [
        (0xff, 16_000_000, 16384 + 14 + 1040000),
        (0xc6, 16_000_000, 258 + 14 + 65600),
        (0x62, 1_000_000, 65003),
        (0xd3, 128000, 532),
    ] {
        let mut s = Atmega328pSystem::new();
        s.flash_controller.fuses.low = low;
        s.load_flash(0, &[0, 0]);
        s.external_reset();
        assert_eq!(s.sys_clk_hz(), hz);
        s.run_until(Tick(delay - 1));
        assert_eq!(s.cpu.pc, 0);
        let mut s = s.fork().unwrap();
        s.step_one();
        assert_eq!(s.cpu.pc, 0);
        s.step_one();
        assert_eq!(s.cpu.pc, 1);
    }
}

proptest::proptest! {
    #[test]
    fn clock_windows(div in 0u8..=8,low in proptest::sample::select(vec![0xffu8,0x62,0xe2,0xc3]),end in 8u64..3000) {
        let mut s=Atmega328pSystem::new();
        s.flash_controller.fuses.low=low;
        s.load_flash(0,&[0,0x93,0x61,0,0x10,0x93,0x61,0,0xff,0xcf]);
        s.cpu.r[16]=128;
        s.cpu.r[17]=div;
        s.timer0.tccrb=1;
        s.wdt.io_write(0x60,0x40);
        let mut slow=s.fork().unwrap();
        s.run_until(Tick(end));
        while slow.current_tick.0<end {slow.step_one().unwrap();}
        use mimop::state::SaveState;
        proptest::prop_assert_eq!(s.save_state().unwrap(),slow.save_state().unwrap());
    }
}

// DS40002061B §§8.6, 9.11, 11.8 and 27.8.12. Programming and
// watchdog time continue across changes of the synchronous divider.
#[test]
fn independent_deadlines() {
    let mut s = Atmega328pSystem::new();
    s.wdt.io_write(0x60, 0x40);
    s.eeprom.io_write(0x3f, 4);
    s.eeprom.io_write(0x3f, 2);
    assert_eq!(s.eeprom.next_event_in(), 54400);
    s.flash_controller.arm(3, 0);
    s.flash_controller.spm(0x3fff, 0, 0, 0).unwrap();
    s.current_tick = Tick(800);
    s.advance_peripherals(800);
    s.write_clkpr(128);
    s.write_clkpr(3);
    let mut s = s.fork().unwrap();
    assert_eq!(s.wdt.countdown(), 31900);
    assert_eq!(s.eeprom.next_event_in(), 6700);
    s.flash_controller.advance(9699, &mut s.flash);
    assert!(s.flash_controller.enabled());
    s.flash_controller.advance(9700, &mut s.flash);
    assert!(!s.flash_controller.enabled());
}

// DS40002061B §§10.2, 10.5 and Table 9-12.
#[test]
fn rc_wakeup_and_bod() {
    for (efuse, level) in [(4, Some(4300)), (5, Some(2700)), (6, Some(1800)), (7, None)] {
        let mut s = Atmega328pSystem::new();
        s.flash_controller.fuses.low = 0xe2;
        s.flash_controller.fuses.extended = efuse;
        s.load_flash(0, &[0x88, 0x95, 0xff, 0xcf]);
        assert_eq!(s.bod_level_mv(), level);
        s.power.write_bod(0x60, 0);
        s.power.write_bod(0x40, 1);
        s.power.smcr = 5;
        s.extint.io_write(0x3d, 1);
        s.step_one();
        let end = 11 + if level.is_some() { 480 } else { 0 };
        s.run_until(Tick(end - 1));
        assert!(s.sleep_mode().is_some());
        let mut s = s.fork().unwrap();
        s.step_one();
        assert!(s.sleep_mode().is_none());
    }
}

// DS40002061B §§9.8, 9.12.2.
#[test]
fn invalid_clock_stops() {
    for low in [0xf0, 0xf1, 0xf2, 0xf3, 0xf4] {
        let mut s = Atmega328pSystem::new();
        s.flash_controller.fuses.low = low;
        s.load_flash(0, &[0, 0]);
        assert!(s.step_one().is_none());
        assert!(s.halt_reason().is_some());
    }
}
