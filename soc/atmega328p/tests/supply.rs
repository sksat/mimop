//! Supply voltage, brown-out detection and the calibrated RC oscillator
//! (DS40002061B sections 9.6, 9.12.1, 11.3 and 11.5, tables 29-11 and 29-12, figure 31-370).
use mimop::{assert_dsl::MemWidth, bus::BusAccessor, state::SaveState, time::Tick};
use mimop_atmega328p::{bus::AvrBusCtx, system::Atmega328pSystem};

const PORF: u8 = 1;
const BORF: u8 = 4;
const OSCCAL: u16 = 0x66;

/// A chip that loads `r16` with 0x5a and then loops.
fn chip(extended: u8) -> Atmega328pSystem {
    let mut s = Atmega328pSystem::new();
    s.flash_controller.fuses.extended = extended;
    // LDI r16, 0x5a; RJMP .
    s.load_flash(0, &[0x0a, 0xe5, 0xff, 0xcf]);
    s.run_until(Tick(100));
    assert_eq!(s.cpu.r[16], 0x5a);
    s
}

#[test]
fn supply_below_the_level_resets_until_it_is_back() {
    // (BODLEVEL, typical level)
    for (fuse, level) in [(0xfe, 1800), (0xfd, 2700), (0xfc, 4300)] {
        let mut s = chip(fuse);
        s.bus.write8(&AvrBusCtx, 0x100, 0xa5).unwrap();
        s.set_supply_mv(level - 25);
        assert_eq!(s.cpu.pc, 1, "the detector acts below the lower threshold");
        s.set_supply_mv(level - 26);
        assert_eq!(s.cpu.pc, 0);
        assert_eq!(s.wdt.mcusr(), PORF | BORF);
        assert_eq!(s.read_memory_u64(0x100, MemWidth::U8).unwrap(), 0xa5);

        // The reset lasts, whatever time passes, until the upper threshold.
        s.run_until(Tick(10_000_000));
        s.set_supply_mv(level + 24);
        s.run_until(Tick(20_000_000));
        assert_eq!((s.cpu.pc, s.current_tick), (0, Tick(20_000_000)));
        s.set_supply_mv(level + 25);
        // 16K clocks of start-up, 14 clocks and 65 ms.
        let release = 20_000_000 + 16_384 + 14 + 1_040_000;
        s.run_until(Tick(release));
        assert_eq!(s.cpu.pc, 0);
        s.run_until(Tick(release + 3));
        assert_eq!(s.cpu.pc, 1);
    }
}

#[test]
fn power_on_reset_needs_no_detector_and_loses_the_memory() {
    let mut s = chip(0xff);
    s.bus.write8(&AvrBusCtx, 0x100, 0xa5).unwrap();
    s.set_supply_mv(1300);
    assert_eq!((s.cpu.pc, s.wdt.mcusr()), (1, PORF));
    s.set_supply_mv(1299);
    assert_eq!((s.cpu.pc, s.wdt.mcusr()), (0, PORF));
    assert_eq!(
        (s.cpu.r[16], s.read_memory_u64(0x100, MemWidth::U8).unwrap()),
        (0, 0)
    );
    s.set_supply_mv(1400);
    s.run_until(Tick(5_000_000));
    assert_eq!(s.cpu.pc, 0);
    s.set_supply_mv(1401);
    s.run_until(Tick(10_000_000));
    assert_eq!(s.cpu.pc, 1);
}

#[test]
fn the_brown_out_flag_goes_with_the_power() {
    let mut s = chip(0xfc);
    s.set_supply_mv(3000);
    assert_eq!(s.wdt.mcusr(), PORF | BORF);
    s.set_supply_mv(0);
    assert_eq!(s.wdt.mcusr(), PORF);
    // The brown-out detector still holds the chip above the power-on threshold.
    s.set_supply_mv(3000);
    s.run_until(Tick(5_000_000));
    assert_eq!(s.cpu.pc, 0);
}

#[test]
fn a_chip_held_by_a_low_supply_steps_and_saves_like_any_other() {
    let mut s = chip(0xfd);
    s.set_supply_mv(2000);
    let mut stepped = s.fork().unwrap();
    s.run_until(Tick(400));
    while stepped.current_tick.0 < 400 {
        stepped.step_one().unwrap();
    }
    assert_eq!(s.save_state().unwrap(), stepped.save_state().unwrap());
    for s in [&mut s, &mut stepped] {
        s.set_supply_mv(5000);
        s.run_until(Tick(2_000_000));
        assert_eq!(s.cpu.r[16], 0x5a);
    }
}

#[test]
fn the_detector_sleeps_while_firmware_turned_it_off() {
    let mut s = Atmega328pSystem::new();
    s.flash_controller.fuses.extended = 0xfd;
    // Power-down with BODS: SMCR = SM1 | SE, then BODS | BODSE and BODS within four clocks.
    let program: [u16; 9] = [
        0xe005, // LDI r16, 5
        0xbf03, // OUT SMCR, r16
        0xe600, // LDI r16, 0x60
        0xe410, // LDI r17, 0x40
        0xbf05, // OUT MCUCR, r16
        0xbf15, // OUT MCUCR, r17
        0x9588, // SLEEP
        0xcfff, // RJMP .
        0x0000,
    ];
    let bytes: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
    s.load_flash(0, &bytes);
    s.run_until(Tick(100));
    assert!(s.sleep_mode().is_some());
    s.set_supply_mv(2000);
    assert!(s.sleep_mode().is_some());
    assert_eq!(s.wdt.mcusr(), PORF);
}

#[test]
fn osccal_trims_the_oscillator_and_the_writes_it_times() {
    let run = |value: Option<u8>| {
        let mut s = Atmega328pSystem::new();
        s.flash_controller.fuses.low = 0xe2;
        let mut program = vec![];
        if let Some(v) = value {
            let ldi = 0xe000 | u16::from(v >> 4) << 8 | u16::from(v & 15);
            program.extend([ldi, 0x9300, OSCCAL]); // LDI r16, v; STS OSCCAL, r16
        }
        program.push(0xcfff);
        let bytes: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
        s.load_flash(0, &bytes);
        s.run_until(Tick(200));
        s
    };
    let hz = |v| run(v).sys_clk_hz();
    assert_eq!(hz(None), 8_000_000);
    // The curve of figure 31-370: both ranges rise and the upper one starts below the end of
    // the lower one.
    for (value, khz) in [(0, 4200), (0x40, 5850), (0x80, 6300), (0xf0, 11_900)] {
        assert_eq!(hz(Some(value)), khz * 1000, "{value:#x}");
    }
    assert!(hz(Some(0x7f)) > 9_000_000 && hz(Some(0xff)) > 13_000_000);
    let curve: Vec<u32> = (0..=255).map(|v| hz(Some(v))).collect();
    assert!(curve[..128].is_sorted() && curve[128..].is_sorted());

    // The number of oscillator cycles of an EEPROM write does not change.
    let cycles = |value| {
        let mut s = run(value);
        s.eeprom.io_write(0x3f, 4);
        s.eeprom.io_write(0x3f, 6);
        let start = s.current_tick.0;
        while s.eeprom.is_busy() {
            s.step_one().unwrap();
        }
        s.current_tick.0 - start
    };
    assert!(cycles(None).abs_diff(cycles(Some(0))) <= 2);
}

#[test]
fn osccal_does_not_change_a_crystal_clock() {
    let mut s = Atmega328pSystem::new();
    // LDI r16, 0; STS OSCCAL, r16; RJMP .
    let program = [0xe000u16, 0x9300, OSCCAL, 0xcfff];
    let bytes: Vec<u8> = program.iter().flat_map(|w| w.to_le_bytes()).collect();
    s.load_flash(0, &bytes);
    s.run_until(Tick(50));
    assert_eq!(s.sys_clk_hz(), 16_000_000);
}
