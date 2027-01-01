use crate::bus::Bus;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_cortex_m::v7m::bus::{PollBus, V7mBus};
const TIMER: u32 = 0x40008000;
const PPI: u32 = 0x4001f000;
const RTC: u32 = 0x4000b000;
// PS v1.1 §6.16. SHORTS bypass the PPI synchronizer.
#[test]
fn clear_before_ppi_capture_and_fork() {
    let mut b = Bus::default();
    for (a, v) in [
        (TIMER + 0x510, 0),
        (TIMER + 0x540, 2),
        (TIMER + 0x200, 1),
        (PPI + 0x510, TIMER + 0x140),
        (PPI + 0x514, TIMER + 0x44),
        (PPI + 0x910, TIMER + 4),
        (PPI + 0x800, 1),
        (PPI, 1),
        (TIMER, 1),
    ] {
        b.write32(&(), a, v).unwrap()
    }
    assert_eq!(b.next_event(), Some(Tick(8)));
    b.set_now(Tick(8));
    assert_eq!(b.read32(&(), TIMER + 0x140).unwrap(), 1);
    assert_eq!(b.next_event(), Some(Tick(12)));
    next(&mut b);
    assert_eq!(b.read32(&(), TIMER + 0x544).unwrap(), 1);
    assert_eq!(b.next_event(), None);
    b.write32(&(), PPI + 4, 1).unwrap();
    assert_eq!(b.read32(&(), PPI + 0x500).unwrap(), 0);
}
// PS v1.1 §6.16.1, table 69.
#[test]
fn fixed_channel_starts_timer() {
    let mut b = Bus::default();
    for (a, v) in [
        (0x40000008, 1),
        (RTC + 0x540, 1),
        (RTC + 0x340, 1 << 16),
        (PPI + 0x500, 1 << 31),
        (TIMER + 0x510, 0),
        (TIMER + 0x540, 2),
        (RTC, 1),
    ] {
        b.write32(&(), a, v).unwrap()
    }
    b.set_now(Tick(64000));
    b.set_now(Tick(65954));
    assert_eq!(b.next_event(), Some(Tick(65956)));
    next(&mut b);
    assert_eq!(b.next_event(), Some(Tick(65964)));
}
#[test]
fn ppi_feedback_advances_one_clock_at_a_time() {
    let mut b = Bus::default();
    for (a, v) in [
        (TIMER + 0x504, 1),
        (TIMER + 0x540, 1),
        (TIMER + 0x200, 1),
        (PPI + 0x510, TIMER + 0x140),
        (PPI + 0x514, TIMER + 8),
        (PPI + 0x500, 1),
        (TIMER, 1),
        (TIMER + 8, 1),
    ] {
        let _ = b.write32(&(), a, v);
    }
    for tick in (4..=40).step_by(4) {
        assert_eq!(b.next_event(), Some(Tick(tick)));
        next(&mut b);
    }
}

#[test]
fn startup_registers() {
    let mut b = Bus::default();
    let dcdcen0 = 0x40000580;
    assert_eq!(b.read32(&(), dcdcen0).unwrap(), 0);
    b.write32(&(), dcdcen0, 1).unwrap();
    assert_eq!(b.read32(&(), dcdcen0).unwrap(), 1);
    assert!(b.read32(&(), 0x4000057c).is_err());
    assert_eq!(b.read32(&(), TIMER + 0x510).unwrap(), 4);
    assert_eq!(b.read32(&(), 0x50000a3c).unwrap(), 2);
    assert!(b.write32(&(), 0x50000a40, 1).is_err());
    b.write32(&(), 0x50000808, 1 << 15).unwrap();
    b.write32(&(), 0x50000818, 1 << 15).unwrap();
    assert_eq!(b.outputs(), (1 << 47, 1 << 47));
    let protect = 0x10001208;
    assert!(b.write32(&(), protect, 0x5a).is_err());
    b.write32(&(), 0x4001e504, 1).unwrap();
    b.write32(&(), protect, 0x5a).unwrap();
    b.reset();
    assert_eq!(b.read32(&(), protect).unwrap(), 0x5a);
    assert_eq!(b.read32(&(), 0x4001e504).unwrap(), 0);
}
#[test]
// PS v1.1 §§5.4.2, 5.4.4.
fn lfclk_sources_and_irq() {
    use mimop_cortex_m::v7m::nvic::Nvic;
    for source in 0..=2 {
        let mut b = Bus::default();
        let mut nvic = Nvic::new();
        let clock = 0x40000000;
        b.write32(&(), clock + 0x518, source).unwrap();
        b.write32(&(), clock + 8, 1).unwrap();
        assert_eq!(b.read32(&(), clock + 0x104).unwrap(), 0);
        if source == 1 {
            next(&mut b);
        }
        b.set_now(Tick([64000, 16000000, 1][source as usize]));
        assert_eq!(b.read32(&(), clock + 0x418).unwrap(), source | 1 << 16);
        b.write32(&(), clock + 0x304, 2).unwrap();
        b.sample(&mut nvic);
        assert!(nvic.line_level(0));
        b.write32(&(), clock + 0x104, 0).unwrap();
        b.sample(&mut nvic);
        assert!(!nvic.line_level(0));
    }
}
#[test]
fn timer_prescaler_and_wrap() {
    let mut b = Bus::default();
    b.write32(&(), TIMER + 0x508, 1).unwrap();
    b.write32(&(), TIMER + 0x540, 1).unwrap();
    b.write32(&(), TIMER, 1).unwrap();
    assert_eq!(b.next_event(), Some(Tick(64)));
    b.set_now(Tick(63));
    assert_eq!(b.next_event(), Some(Tick(64)));
    b.set_now(Tick(64));
    assert_eq!(b.next_event(), Some(Tick(256 * 64)));
}
#[test]
fn strict_endpoints_and_shared_modes() {
    let mut b = Bus::default();
    assert!(b.write32(&(), PPI + 0x514, TIMER + 0x540).is_err());
    assert!(b.failure.take().unwrap().contains("TIMER0"));
    // nRF52840 PS, Peripheral interface — Shared resources.
    for (mode, name) in [(9, "TWIS"), (2, "SPIS")] {
        b.write32(&(), 0x40003500, 7).unwrap();
        assert!(b.write32(&(), 0x40003500, mode).is_err());
        assert!(b.failure.take().unwrap().contains(name));
        b.write32(&(), 0x40003500, 0).unwrap();
        b.write32(&(), 0x40003500, mode).unwrap();
        assert_eq!(b.read32(&(), 0x40003500).unwrap(), mode);
        b.write32(&(), 0x40003500, 0).unwrap();
    }
}

const ADC: u32 = 0x40007000;
const PWM: u32 = 0x4001c000;
const WDT: u32 = 0x40010000;
const RNG: u32 = 0x4000d000;
const TEMP: u32 = 0x4000c000;
const NVMC: u32 = 0x4001e000;
fn writes(b: &mut Bus, base: u32, values: &[(u32, u32)]) {
    for &(o, v) in values {
        b.write32(&(), base + o, v).unwrap();
    }
}
fn next(b: &mut Bus) {
    b.set_now(b.next_event().unwrap());
}
#[test]
fn flash_loader() {
    let mut b = Bus::default();
    assert!(b.write32(&(), 4096, 0).is_err());
    for v in [0xff0, 0xf0f] {
        writes(&mut b, NVMC, &[(0x504, 1)]);
        b.write32(&(), 4096, v).unwrap();
        assert_eq!(b.read32(&(), NVMC + 0x400).unwrap(), 0);
        next(&mut b);
    }
    assert_eq!(b.peek(4096, 4), Some(0xf00));
    writes(&mut b, NVMC, &[(0x504, 2), (0x508, 4096)]);
    next(&mut b);
    assert_eq!(b.peek(4096, 4), Some(!0));
}
#[test]
fn scan_limits() {
    let mut b = Bus::default();
    writes(
        &mut b,
        ADC,
        &[
            (0x500, 1),
            (0x510, 9),
            (0x51c, 900 << 16),
            (0x520, 1),
            (0x62c, 0x20000000),
            (0x630, 2),
            (0, 1),
        ],
    );
    next(&mut b);
    writes(&mut b, ADC, &[(4, 1)]);
    while b.next_event().is_some() {
        next(&mut b)
    }
    assert_eq!(b.peek(0x20000000, 4), Some(938));
    for o in [0x104, 0x118] {
        assert_eq!(b.read32(&(), ADC + o).unwrap(), 1);
    }
    assert_eq!(b.read32(&(), ADC + 0x634).unwrap(), 2);
}
#[test]
fn pwm_pin_and_stop() {
    for base in [PWM, 0x40021000, 0x40022000, 0x4002d000] {
        let mut b = Bus::default();
        b.write32(&(), 0x20000000, 0x8005).unwrap();
        writes(
            &mut b,
            base,
            &[
                (0x560, 13),
                (0x508, 10),
                (0x520, 0x20000000),
                (0x524, 1),
                (0x500, 1),
                (0x200, 1),
                (8, 1),
            ],
        );
        assert_ne!(b.pads & 8192, 0);
        b.set_now(Tick(20));
        assert_eq!(b.pads & 8192, 0);
        b.set_now(Tick(40));
        assert_eq!(b.read32(&(), base + 0x104).unwrap(), 1);
        assert_eq!(b.next_event(), None);
    }
}
#[test]
fn watchdog_requests() {
    let mut b = Bus::default();
    writes(
        &mut b,
        WDT,
        &[(0x504, 31), (0x508, 3), (0, 1), (0x600, 0x6e524635)],
    );
    assert_eq!(b.read32(&(), WDT + 0x404).unwrap(), 2);
    b.set_now(Tick(100));
    writes(&mut b, WDT, &[(0x604, 0x6e524635)]);
    assert_eq!(b.next_event(), Some(Tick(62600)));
    next(&mut b);
    assert_eq!(b.read32(&(), WDT + 0x100).unwrap(), 1);
}
#[test]
fn entropy_starts_temperature() {
    let mut b = Bus::default();
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    writes(
        &mut b,
        PPI,
        &[(0x510, RNG + 0x100), (0x514, TEMP), (0x500, 1)],
    );
    writes(&mut b, TEMP, &[(0x304, 1)]);
    writes(&mut b, RNG, &[(0x200, 1), (0x304, 1), (0, 1)]);
    next(&mut b);
    b.sample(&mut nvic);
    assert!(nvic.line_level(13));
    assert!(!nvic.line_level(12));
    next(&mut b);
    next(&mut b);
    b.sample(&mut nvic);
    assert!(nvic.line_level(12));
    assert_eq!(b.read32(&(), TEMP + 0x508).unwrap(), 100);
    assert_eq!(b.next_event(), None);
}

#[test]
fn ram_programmer_replaces_cached_code() {
    use crate::system::System;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    let mut s = System::default();
    let target = 0x8000;
    let ram = 0x20000000;
    // Return a different constant after clearing one bit of MOVS.
    s.bus.load_flash(target as usize, &[3, 0x20, 0x70, 0x47]);
    s.cpu.set_pc(target);
    s.run(Tick(1), |_| {});
    assert_eq!(s.cpu.read_reg(0), 3);
    writes(&mut s.bus, NVMC, &[(0x504, 1)]);
    // Store the word, poll READY, then jump to the programmed address.
    s.bus.load_sram(
        0,
        &[0x08, 0x60, 0x13, 0x68, 0, 0x2b, 0xfc, 0xd0, 0x20, 0x47],
    );
    s.cpu.set_pc(ram);
    s.cpu.write_reg(0, 0x47702001);
    s.cpu.write_reg(1, target);
    s.cpu.write_reg(2, NVMC + 0x400);
    s.cpu.write_reg(4, target + 1);
    s.cpu.set_lr(ram + 11);
    s.bus.load_sram(10, &[0x30, 0xbf]);
    s.run(Tick(5000), |_| {});
    assert_eq!(s.halt, None);
    assert_eq!(s.cpu.read_reg(0), 1);
    assert_eq!(s.cpu.pc(), ram + 12);
}

#[test]
// PS §§4.3.7, 4.3.10.1. The timing margin does not increase erase credit.
fn partial_erase_and_uicr_are_independent() {
    let mut b = Bus::default();
    let customer = 0x10001080;
    writes(&mut b, NVMC, &[(0x504, 1)]);
    for a in [customer, 8192] {
        b.write32(&(), a, 0).unwrap();
        next(&mut b)
    }
    writes(&mut b, NVMC, &[(0x504, 2), (0x51c, 43), (0x518, 8192)]);
    assert_eq!(b.next_event(), Some(Tick(2 * 41 * 64 + 43 * 1050 * 64)));
    next(&mut b);
    assert_eq!(b.read32(&(), NVMC + 0x400).unwrap(), 1);
    writes(&mut b, NVMC, &[(0x518, 8192)]);
    next(&mut b);
    assert_eq!(b.peek(8192, 4), Some(!0));
    assert_eq!(b.read32(&(), customer).unwrap(), 0);
    writes(&mut b, NVMC, &[(0x514, 1)]);
    next(&mut b);
    assert_eq!(b.read32(&(), customer).unwrap(), !0);
}

#[test]
// PS v1.1 §§6.23.5–6. START alone starts the local timer.
fn timer_averages_before_end_and_latches_pointer() {
    let mut b = Bus::default();
    b.analog[0] = Some(900);
    writes(
        &mut b,
        ADC,
        &[
            (0x500, 1),
            (0x510, 1),
            (0x518, 0),
            (0x5f4, 1),
            (0x5f8, 4096 + 160),
            (0x62c, 0x20000000),
            (0x630, 1),
            (0, 1),
        ],
    );
    writes(&mut b, ADC, &[(0x62c, 0x20000004)]);
    b.set_now(Tick(384));
    assert_eq!(b.read32(&(), ADC + 0x634).unwrap(), 0);
    b.analog[0] = Some(2700);
    b.set_now(Tick(1024));
    assert_eq!(b.peek(0x20000000, 4), Some(512));
    assert_eq!(b.next_event(), None);
}
#[test]
fn equal_deadlines_latch_before_ppi_stops_rng() {
    let mut b = Bus::default();
    writes(
        &mut b,
        PPI,
        &[(0x510, TEMP + 0x100), (0x514, RNG + 4), (0x500, 1)],
    );
    writes(&mut b, RNG, &[(0, 1)]);
    b.set_now(Tick(122 * 64));
    writes(&mut b, TEMP, &[(0, 1)]);
    b.set_now(Tick(158 * 64));
    assert_eq!(b.read32(&(), RNG + 0x100).unwrap(), 1);
    next(&mut b);
    assert_eq!(b.next_event(), None);
}
#[test]
fn pwm_loops_both_sequences_then_releases_pin() {
    let mut b = Bus::default();
    b.write32(&(), 0x20000000, 0x80050005).unwrap();
    writes(
        &mut b,
        PWM,
        &[
            (0x560, 47),
            (0x508, 10),
            (0x520, 0x20000000),
            (0x524, 1),
            (0x540, 0x20000002),
            (0x544, 1),
            (0x514, 2),
            (0x500, 1),
            (0x200, 16),
            (8, 1),
        ],
    );
    for (t, high) in [(0, false), (40, true), (80, false), (120, true)] {
        b.set_now(Tick(t));
        assert_eq!(b.pads >> 47 != 0, high);
    }
    b.set_now(Tick(160));
    assert_eq!(b.read32(&(), PWM + 0x11c).unwrap(), 1);
    assert_eq!(b.outputs().0, 0);
    assert_eq!(b.next_event(), None);
}
#[test]
fn unsupported_peripheral_modes_fail_at_the_register() {
    for (base, o, v, label) in [
        (ADC, 0x518, 4, "SAADC"),
        (PWM, 0x560, 48, "PWM0"),
        (RNG, 0x504, 2, "RNG"),
        (TEMP, 0x520, 1, "TEMP"),
        (WDT, 0x50c, 2, "WDT"),
        (NVMC, 0x504, 3, "NVMC"),
    ] {
        let mut b = Bus::default();
        assert!(b.write32(&(), base + o, v).is_err());
        let reason = b.failure.unwrap();
        assert!(
            reason.contains(label) && reason.contains(&format!("{:#010x}", base + o)),
            "{reason}"
        );
    }
}

#[test]
fn wdt_sleep_holds_remaining_time_and_timeout_interrupt_precedes_reset() {
    let mut b = Bus::default();
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    writes(&mut b, WDT, &[(0x504, 15), (0x50c, 0), (0x304, 1), (0, 1)]);
    b.set_now(Tick(100));
    b.watchdog_sleep(true);
    assert_eq!(b.next_event(), None);
    b.set_now(Tick(1100));
    b.watchdog_sleep(false);
    assert_eq!(b.next_event(), Some(Tick(32250)));
    next(&mut b);
    b.sample(&mut nvic);
    assert!(nvic.line_level(16));
    assert_eq!(b.next_event(), Some(Tick(36157)));
    next(&mut b);
    assert!(matches!(b.sample(&mut nvic), crate::bus::Action::Reset));
    b.dog_reset();
    assert_eq!(b.read32(&(), 0x40000400).unwrap(), 2);
    b.write32(&(), 0x40000400, 2).unwrap();
    assert_eq!(b.read32(&(), 0x40000400).unwrap(), 0);
}

#[test]
fn saadc_differential_dma_checks_the_entire_buffer() {
    let mut b = Bus::default();
    b.analog[1] = Some(1800);
    writes(
        &mut b,
        ADC,
        &[
            (0x500, 1),
            (0x510, 1),
            (0x514, 2),
            (0x518, 1 << 20),
            (0x62c, 0x2003fffe),
            (0x630, 2),
        ],
    );
    assert!(b.write32(&(), ADC, 1).is_err());
    assert!(b.failure.take().unwrap().contains("EasyDMA"));
    writes(&mut b, ADC, &[(0x630, 1), (0, 1), (4, 1)]);
    next(&mut b);
    next(&mut b);
    assert_eq!(b.peek(0x2003fffe, 2).unwrap() as i16, -256);
}
#[test]
fn pwm_latches_the_sequence_and_defers_period_changes() {
    let mut b = Bus::default();
    b.write32(&(), 0x20000000, 0x80058008).unwrap();
    writes(
        &mut b,
        PWM,
        &[
            (0x560, 13),
            (0x508, 10),
            (0x520, 0x20000000),
            (0x524, 2),
            (0x500, 1),
            (8, 1),
        ],
    );
    b.set_now(Tick(4));
    writes(&mut b, PWM, &[(0x520, 0x20000008), (0x508, 6)]);
    b.set_now(Tick(32));
    assert_eq!(b.next_event(), Some(Tick(40)));
    b.set_now(Tick(40));
    assert_eq!(b.next_event(), Some(Tick(60)));
}

#[test]
fn usb_power_and_hfxo_gate_attach() {
    use mimop::usb::{Status, UsbHost};
    let mut b = Bus::default();
    b.usb.wired = true;
    b.set_cable(true);
    assert_eq!(b.read32(&(), 0x4000011c).unwrap(), 1);
    assert_eq!(b.read32(&(), 0x40000438).unwrap(), 1);
    for (a, v) in [
        (0x4006ec00, 0x9375),
        (0x4006ed14, 3),
        (0x4006ec00, 0x9375),
        (0x40027500, 1),
        (0x40027504, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.read32(&(), 0x40027400).unwrap(), 1 << 11);
    b.set_now(Tick(640));
    assert_eq!(b.read32(&(), 0x40000124).unwrap(), 1);
    assert_eq!(b.status(), Status::Detached);
    b.write32(&(), 0x40000000, 1).unwrap();
    b.set_now(Tick(640 + 306 * 64 + 9));
    assert_eq!(b.status(), Status::Debounce);
    b.set_cable(false);
    assert_eq!(b.read32(&(), 0x40000120).unwrap(), 1);
    assert_eq!(b.status(), Status::Detached);
    assert_eq!(b.next_event(), None);
    assert!(b.write32(&(), 0x4006ed14, 3).is_err());
}

// Debug probes walk the FICR and the ROM table to recognise the chip.
#[test]
fn chip_identity() {
    use crate::System;
    use mimop_cortex_m::bmp::Machine;
    let mut s = System::default();
    let mut word = |a| s.mapped(0, a).unwrap();
    assert_eq!(word(0x1000_0100), 0x52840);
    assert_eq!(word(0x1000_005c), !0);
    // Nordic Semiconductor (JEP106 bank 2, 0x44), part 8.
    let id = [0xe00f_ffd0, 0xe00f_ffe0, 0xe00f_ffe4, 0xe00f_ffe8].map(&mut word);
    assert_eq!(id, [2, 0x08, 0x40, 0x0c]);
    // The components it lists are still Arm's.
    assert_eq!(word(0xe000_efd0), 4);
}

// PS v1.1 §§6.22.10, 6.29.8.
#[test]
fn compare_channels_by_instance() {
    for (base, n) in [
        (RTC, 3),
        (0x40011000, 4),
        (0x40024000, 4),
        (TIMER, 4),
        (0x4001a000, 6),
    ] {
        let mut b = Bus::default();
        assert!(b.write32(&(), base + 0x540 + 4 * (n - 1), 1).is_ok());
        assert!(b.write32(&(), base + 0x540 + 4 * n, 1).is_err());
    }
}

// PS v1.1 §6.21.4.1 and §4.3.10.1.
#[test]
fn startup_once_per_rng_run_and_full_erase() {
    for (config, period) in [(0, 30), (1, 120)] {
        let mut b = Bus::default();
        writes(&mut b, RNG, &[(0x504, config), (0, 1)]);
        assert_eq!(b.next_event(), Some(Tick(64 * (128 + period))));
        next(&mut b);
        assert_eq!(b.next_event(), Some(Tick(64 * (128 + 2 * period))));
    }
    let mut b = Bus::default();
    writes(&mut b, NVMC, &[(0x504, 2), (0x50c, 1)]);
    assert_eq!(b.next_event(), Some(Tick(169000 * 64)));
}

// PS v1.1 §§5.4.1, 5.4.3.22, 5.4.4, TSX-3225.
#[test]
fn crystal_debounce_and_rc_fallback() {
    let mut b = Bus::default();
    let c = 0x40000000;
    assert_eq!(b.read32(&(), c + 0x528).unwrap(), 16);
    writes(&mut b, c, &[(0x528, 20), (0, 1), (0x518, 1), (8, 1)]);
    assert_eq!(b.next_event(), Some(Tick(370 * 64)));
    b.set_now(Tick(64000));
    assert_eq!(b.read32(&(), c + 0x418).unwrap(), 1 << 16);
    assert_eq!(b.read32(&(), c + 0x104).unwrap(), 0);
}

// PS v1.1 §§6.9, 6.10.
#[test]
fn latched_sense_reasserts_port_and_pin_ownership_is_exclusive() {
    let mut b = Bus::default();
    let g = 0x40006000;
    writes(&mut b, 0x50000000, &[(0x524, 1), (0x700, 3 << 16)]);
    assert_eq!(b.read32(&(), g + 0x17c).unwrap(), 1);
    writes(&mut b, g, &[(0x17c, 0)]);
    writes(&mut b, 0x50000300, &[(0x524, 1), (0x520, 1)]);
    assert_eq!(b.read32(&(), g + 0x17c).unwrap(), 0);
    writes(&mut b, 0x50000000, &[(0x520, 1)]);
    assert_eq!(b.read32(&(), g + 0x17c).unwrap(), 1);
    writes(&mut b, g, &[(0x510, 3)]);
    assert!(b.write32(&(), g + 0x514, 1).is_err());
}

// PS v1.1 §6.22.2.
#[test]
fn rtc_restart_reloads_prescaler() {
    let mut b = Bus::default();
    writes(&mut b, 0x40000000, &[(8, 1)]);
    next(&mut b);
    writes(&mut b, RTC, &[(0x508, 1), (0, 1), (0x508, 0)]);
    assert_eq!(b.read32(&(), RTC + 0x508).unwrap(), 1);
    b.set_now(Tick(67000));
    writes(&mut b, RTC, &[(4, 1), (0, 1)]);
    b.set_now(Tick(70000));
    assert_eq!(b.read32(&(), RTC + 0x504).unwrap(), 0);
    b.set_now(Tick(70907));
    assert_eq!(b.read32(&(), RTC + 0x504).unwrap(), 1);
}

// PS v1.1 §6.16. Simultaneous group enable wins regardless of channel order.
#[test]
fn group_enable_wins_over_fork_disable() {
    let mut b = Bus::default();
    writes(
        &mut b,
        PPI,
        &[
            (0x800, 2),
            (0x808, 2),
            (0x510, TEMP + 0x100),
            (0x514, PPI),
            (0x910, PPI + 12),
            (0x500, 1),
        ],
    );
    writes(&mut b, TEMP, &[(0, 1)]);
    next(&mut b);
    assert_eq!(b.read32(&(), PPI + 0x500).unwrap(), 1);
    next(&mut b);
    assert_eq!(b.read32(&(), PPI + 0x500).unwrap(), 3);
}

// PS v1.1 §§5.3.3, 5.3.3.1, 5.3.6.8, 5.3.7.11.
#[test]
fn off_firmware_and_debug_execution() {
    use crate::System;
    use mimop::debug::DebugTarget;
    use mimop::usb::link::Controller;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    for debug in [false, true] {
        let mut s = System::default();
        // Load SYSTEMOFF, store 1, then loop if the CPU is still powered.
        s.bus
            .load_flash(0, &[1, 0x48, 1, 0x21, 1, 0x60, 0xfe, 0xe7, 0, 5, 0, 0x40]);
        s.bus.usb.wired = true;
        writes(&mut s.bus, 0x40000000, &[(0x51c, 0xa5), (0x520, 0x5a)]);
        if debug {
            s.run_until_stop(Tick(40));
        } else {
            s.run(Tick(40), |_| {});
        }
        assert_eq!(s.executed, if debug { 40 } else { 3 });
        s.change_cable(true);
        assert_eq!(s.bus.read32(&(), 0x40000400).unwrap(), 1 << 20);
        assert_eq!(s.bus.read32(&(), 0x4000051c).unwrap(), 0xa5);
        assert_eq!(s.bus.read32(&(), 0x40000520).unwrap(), 0x5a);
    }
}

// PS v1.1 §§5.3.6.8, 5.3.7.11, 5.3.7.21–23 and 6.10.2.
#[test]
fn retained_reset_sources_and_pending_detect() {
    let mut b = Bus::default();
    let c = 0x40000000;
    writes(
        &mut b,
        c,
        &[(0x51c, 0xff), (0x904, 3 << 16), (0x908, 1 << 16)],
    );
    b.soft_reset();
    assert_eq!(b.read32(&(), c + 0x900).unwrap(), 0x2ffff);
    assert_eq!(b.read32(&(), c + 0x51c).unwrap(), 255);
    writes(&mut b, 0x50000000, &[(0x700, 3 << 16)]);
    writes(&mut b, c, &[(0x500, 1)]);
    assert!(b.power_transition(false, 0));
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 0x10004);
    writes(&mut b, c, &[(0x400, 4)]);
    b.pin_reset();
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 0x10001);
    assert_eq!(b.read32(&(), c + 0x51c).unwrap(), 0);
    assert_eq!(b.read32(&(), c + 0x900).unwrap(), 0xffff);
    writes(&mut b, c, &[(0x500, 1)]);
    assert!(!b.power_transition(false, 0));
    assert!(b.power_transition(true, 0));
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 0x50001);
    b.write32(&(), c + 0x908, 1).unwrap();
}

// PS v1.1 §§6.36.2, 6.36.4.9. The register reset value selects HALT=Pause.
#[test]
fn halted_watchdog_preserves_the_remaining_period() {
    use crate::System;
    use mimop::debug::DebugTarget;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    for config in [0, 1, 8, 9] {
        let mut s = System::default();
        s.bus.load_flash(0, &[0xfe, 0xe7]);
        writes(&mut s.bus, WDT, &[(0x504, 15), (0x50c, config), (0, 1)]);
        s.run(Tick(100), |_| {});
        s.halt(0);
        s.run(Tick(40_100), |_| {});
        assert_eq!(s.executed, 100);
        if config & 8 == 0 {
            assert_eq!(s.bus.next_event(), Some(Tick(71_250)));
            s.resume(0);
            s.run_until_stop(Tick(71_250));
        }
        assert_eq!(s.bus.read32(&(), 0x40000400).unwrap(), 2);
    }
}

// PS v1.1 §§4.3.1, 4.3.9.1–2. READYNEXT grants a single buffered flash word.
#[test]
fn buffered_flash_word_waits_for_previous_write() {
    let mut b = Bus::default();
    writes(&mut b, NVMC, &[(0x504, 1)]);
    writes(&mut b, 4096, &[(0, 11)]);
    assert_eq!(b.read32(&(), NVMC + 0x408).unwrap(), 1);
    writes(&mut b, 4096, &[(4, 22)]);
    assert_eq!(b.read32(&(), NVMC + 0x408).unwrap(), 0);
    assert_eq!(b.peek(4100, 4), Some(!0));
    next(&mut b);
    assert_eq!(b.read32(&(), NVMC + 0x408).unwrap(), 1);
    assert_eq!(b.read32(&(), NVMC + 0x400).unwrap(), 0);
    assert_eq!(b.next_event(), Some(Tick(5248)));
    next(&mut b);
    assert_eq!(b.peek(4100, 4), Some(22));
    assert_eq!(b.read32(&(), NVMC + 0x400).unwrap(), 1);
}

// PS v1.1 §§4.3.2, 4.3.7–8, 4.3.9.11–13.
#[test]
fn erase_blocks_flash_fetch_and_does_not_grant_a_write() {
    use crate::System;
    use mimop_cortex_m::v7m::elf::ElfTarget;
    let mut s = System::default();
    s.bus.load_flash(0, &[0xfe, 0xe7]);
    s.bus.load_flash(4096, &[0; 4]);
    writes(
        &mut s.bus,
        NVMC,
        &[
            (0x540, 1),
            (0x548, 5),
            (0x54c, 6),
            (0x504, 2),
            (0x508, 4096),
        ],
    );
    assert_eq!(s.bus.read32(&(), NVMC + 0x540).unwrap(), 1);
    assert_eq!(s.bus.read32(&(), NVMC + 0x548).unwrap(), 5);
    assert_eq!(s.bus.read32(&(), NVMC + 0x54c).unwrap(), 6);
    assert_eq!(s.bus.read32(&(), NVMC + 0x408).unwrap(), 0);
    s.run(Tick(85 * 64000), |_| {});
    assert_eq!(s.executed, 0);
    assert_eq!(s.bus.peek(4096, 4), Some(!0));
    s.run(Tick(85 * 64000 + 1), |_| {});
    assert_eq!(s.executed, 1);
    writes(&mut s.bus, NVMC, &[(0x518, 4096), (0x504, 1)]);
    assert!(s.bus.write32(&(), 8192, 0).is_err());
    assert!(s.bus.failure.unwrap().contains("erase"));
}

// PS v1.1 §4.3.8 gives no cache placement or replacement rule.
#[test]
fn cache_profiling_requires_a_cache_model() {
    let mut b = Bus::default();
    assert!(b.write32(&(), NVMC + 0x540, 0x101).is_err());
    assert!(b.failure.unwrap().contains("profiling"));
}

// PS v1.1 §§6.17.1–2, table 72. MODE and PRESCALER apply immediately.
#[test]
fn pwm_live_clock_preserves_counter_and_pending_top() {
    let mut b = Bus::default();
    b.write32(&(), 0x20000000, 0x8005).unwrap();
    writes(
        &mut b,
        PWM,
        &[
            (0x560, 13),
            (0x508, 10),
            (0x520, 0x20000000),
            (0x524, 1),
            (0x500, 1),
            (8, 1),
        ],
    );
    b.set_now(Tick(8));
    writes(&mut b, PWM, &[(0x508, 12), (0x504, 1), (0x50c, 1)]);
    assert_eq!(b.next_event(), Some(Tick(32)));
    next(&mut b);
    assert_eq!(b.pads & 8192, 0);
    assert_eq!(b.next_event(), Some(Tick(112)));
    next(&mut b);
    assert_ne!(b.pads & 8192, 0);
    writes(&mut b, PWM, &[(0x50c, 0)]);
    assert_eq!(b.next_event(), Some(Tick(132)));
    next(&mut b);
    assert_eq!(b.next_event(), Some(Tick(152)));
    next(&mut b);
    writes(&mut b, PWM, &[(0x504, 0)]);
    assert_eq!(b.next_event(), Some(Tick(180)));
}

// PS v1.1 §§6.23.1.2, 6.23.5–6, 6.23.9.24.
#[test]
fn adc_input_bias_and_sampling_limits() {
    for (config, external, expected) in [
        (1, None, 0),
        (2, None, 938),
        (3, None, 469),
        (2, Some(900), 256),
        ((1 << 20) | 2 | (3 << 4), None, 234),
    ] {
        let mut b = Bus::default();
        b.analog[0] = external;
        writes(
            &mut b,
            ADC,
            &[
                (0x500, 1),
                (0x510, 1),
                (0x514, 2),
                (0x518, config),
                (0x62c, 0x20000000),
                (0x630, 1),
                (0, 1),
                (4, 1),
            ],
        );
        b.set_now(Tick(384));
        assert_eq!(b.peek(0x20000000, 2), Some(expected));
    }
    for (rate, config, over, second) in [(80, 2 << 16, 0, 0), (80, 1 << 24, 1, 0), (80, 0, 0, 2)] {
        let mut b = Bus::default();
        writes(
            &mut b,
            ADC,
            &[
                (0x500, 1),
                (0x510, 1),
                (0x520, second),
                (0x518, config),
                (0x5f4, over),
                (0x5f8, if rate == 0 { 0 } else { 4096 + rate }),
                (0x62c, 0x20000000),
                (0x630, 2),
            ],
        );
        assert!(b.write32(&(), ADC, 1).is_err());
    }
}

// PS v1.1 §§4.4.1.3–12, 4.4.1.14–30, 4.4.1.38.
#[test]
fn factory_calibration_and_identity() {
    let mut b = Bus::default();
    let f = 0x10000000;
    for (o, v) in [
        (0x108, 0x2004),
        (0x404, 0xfffff320),
        (0x430, 0xffff3e10),
        (0x444, 0xffffff50),
        (0xc0c, 0x210),
    ] {
        assert_eq!(b.read32(&(), f + o).unwrap(), v);
    }
    let id = b.read32(&(), f + 0x60).unwrap();
    assert_ne!(id, !0);
    for (i, o) in (0x520..=0x534)
        .step_by(4)
        .chain((0x540..=0x554).step_by(4))
        .chain((0x560..=0x570).step_by(4))
        .enumerate()
    {
        let v = b.read32(&(), f + 0x404 + 4 * i as u32).unwrap();
        b.write32(&(), TEMP + o, v).unwrap();
        assert_eq!(b.read32(&(), TEMP + o).unwrap(), v);
    }
    b.pin_reset();
    assert_eq!(b.read32(&(), f + 0x60).unwrap(), id);
    assert!(b.write32(&(), f + 0x60, 0).is_err());
}

// PS v1.1 §§6.8, 6.8.1. Each instance multiplexes sixteen flags onto its own IRQ.
#[test]
fn egu_trigger_and_interrupt_mask() {
    let mut b = Bus::default();
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    for i in 0..6 {
        let base = 0x40014000 + i * 4096;
        for n in 0..16 {
            writes(&mut b, base, &[(4 * n, 1)]);
            assert_eq!(b.read32(&(), base + 0x100 + 4 * n).unwrap(), 1);
            b.sample(&mut nvic);
            assert!(!nvic.line_level(20 + i as usize));
            writes(&mut b, base, &[(0x304, 1 << n)]);
            b.sample(&mut nvic);
            assert!(nvic.line_level(20 + i as usize));
            writes(&mut b, base, &[(0x308, 1 << n)]);
            b.sample(&mut nvic);
            assert!(!nvic.line_level(20 + i as usize));
            writes(&mut b, base, &[(0x100 + 4 * n, 0)]);
        }
        writes(&mut b, base, &[(0x300, 65535)]);
        assert_eq!(b.read32(&(), base + 0x304).unwrap(), 65535);
        assert!(b.write32(&(), base + 64, 1).is_err());
    }
}

// PS v1.1 §§6.18.1–4, table 76, §§6.18.7.11, 6.18.7.26.
#[test]
fn qdec_direction_reports_and_double_overflow() {
    let mut b = Bus::default();
    let q = 0x40012000;
    writes(
        &mut b,
        q,
        &[
            (0x520, 1),
            (0x524, 0),
            (0x510, 8),
            (0x304, 2),
            (0x500, 1),
            (0, 1),
        ],
    );
    let step = |b: &mut Bus, pair: u64| {
        b.drive = 3;
        b.level = pair;
        b.inputs();
        next(b);
        b.read32(&(), q + 0x50c).unwrap()
    };
    assert_eq!(step(&mut b, 0), 0);
    for p in [1, 3, 2, 0] {
        assert_eq!(step(&mut b, p), 1)
    }
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    b.sample(&mut nvic);
    assert!(nvic.line_level(18));
    writes(&mut b, q, &[(12, 1), (0x104, 0), (0x200, 4)]);
    assert_eq!(b.read32(&(), q + 0x518).unwrap(), 4);
    assert_eq!(step(&mut b, 2), !0);
    assert_eq!(b.read32(&(), q + 0x518).unwrap(), !0);
    for i in 0..16 {
        assert_eq!(step(&mut b, if i % 2 == 0 { 1 } else { 2 }), 2);
    }
    writes(&mut b, q, &[(16, 1), (4, 1)]);
    for (o, v) in [(0x108, 1), (0x10c, 1), (0x110, 1), (0x544, 0), (0x548, 15)] {
        assert_eq!(b.read32(&(), q + o).unwrap(), v);
    }
    assert_eq!(b.next_event(), None);
}

// PS v1.1 §§6.18.2–3.
#[test]
fn qdec_led_and_debounce() {
    let mut b = Bus::default();
    let q = 0x40012000;
    writes(
        &mut b,
        q,
        &[
            (0x520, 1),
            (0x524, 0),
            (0x51c, 13),
            (0x504, 1),
            (0x500, 1),
            (0, 1),
        ],
    );
    assert_eq!(b.next_event(), Some(Tick(112 * 64)));
    next(&mut b);
    assert_ne!(b.pads & 8192, 0);
    next(&mut b);
    assert_eq!(b.pads & 8192, 0);
    writes(&mut b, q, &[(4, 1), (0x528, 1), (0, 1)]);
    b.drive = 1;
    b.set_now(Tick(9000));
    b.level = 1;
    b.inputs();
    b.set_now(Tick(3 * 8192));
    assert_eq!(b.read32(&(), q + 0x514).unwrap(), 0);
    b.set_now(Tick(4 * 8192));
    assert_eq!(b.read32(&(), q + 0x514).unwrap(), 1);
    assert_ne!(b.pads & 8192, 0);
}

// PS v1.1 §§6.5.1–3, 6.12.1. COMP and LPCOMP share one IRQ and one analog front end.
#[test]
fn comparator_ladder_crossings_and_sample_latch() {
    let mut b = Bus::default();
    let c = 0x40013000;
    let mut nvic = mimop_cortex_m::v7m::nvic::Nvic::new();
    b.analog[0] = Some(500);
    writes(
        &mut b,
        c,
        &[
            (0x508, 0),
            (0x530, 31 | (47 << 8)),
            (0x304, 4),
            (0x500, 2),
            (0, 1),
        ],
    );
    next(&mut b);
    assert_eq!(b.read32(&(), c + 0x100).unwrap(), 1);
    b.analog[0] = Some(800);
    b.analog_changed();
    assert_eq!(b.read32(&(), c + 0x10c).unwrap(), 0);
    b.analog[0] = Some(1000);
    b.analog_changed();
    b.sample(&mut nvic);
    assert!(nvic.line_level(19));
    assert_eq!(b.read32(&(), c + 0x10c).unwrap(), 1);
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 0);
    writes(&mut b, c, &[(8, 1)]);
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 1);
    b.analog[0] = Some(700);
    b.analog_changed();
    assert_eq!(b.read32(&(), c + 0x104).unwrap(), 0);
    b.analog[0] = Some(590);
    b.analog_changed();
    assert_eq!(b.read32(&(), c + 0x104).unwrap(), 1);
    writes(
        &mut b,
        c,
        &[
            (4, 1),
            (0x500, 0),
            (0x534, 256),
            (0x50c, 1),
            (0x200, 1),
            (0x500, 2),
            (0, 1),
        ],
    );
    next(&mut b);
    assert_eq!(b.read32(&(), c + 0x400).unwrap(), 1);
}

// PS v1.1 §6.7.2–5, NIST FIPS 197 Appendix C.1.
#[test]
fn ecb_dma_and_abort() {
    let mut b = Bus::default();
    let base = 0x4000e000;
    let ptr = 0x20000000;
    for i in 0..8 {
        let v = if i < 4 { i * 4 } else { (i - 4) * 4 };
        b.write32(
            &(),
            ptr + 4 * i,
            (0x03020100 + v * 0x01010101) * if i < 4 { 1 } else { 17 },
        )
        .unwrap();
    }
    b.write32(&(), base + 0x504, ptr).unwrap();
    b.write32(&(), base, 1).unwrap();
    assert_eq!(b.next_event(), Some(Tick(461)));
    b.set_now(Tick(460));
    assert_eq!(b.read32(&(), ptr + 32).unwrap(), 0);
    b.write32(&(), base + 4, 1).unwrap();
    assert_eq!(b.next_event(), None);
    assert_eq!(b.read32(&(), base + 0x104).unwrap(), 1);
    b.write32(&(), base, 1).unwrap();
    b.write32(&(), ptr, 0).unwrap();
    next(&mut b);
    assert_eq!(b.read32(&(), base + 0x100).unwrap(), 1);
    for (i, v) in [0xd8e0c469, 0x30047b6a, 0x80b7cdd8, 0x5ac5b470]
        .into_iter()
        .enumerate()
    {
        assert_eq!(b.read32(&(), ptr + 32 + i as u32 * 4).unwrap(), v);
    }
}

// PS v1.1 §§6.11.2–7. Loop SDOUT back to SDIN through the board.
#[test]
fn i2s_master() {
    for (width, ratio, data, expected) in [
        (0, 0, 0x81234567, 0x81234567),
        (1, 0, 0xaabbccdd, 0xaabbccdd),
        (2, 1, 0x128055aa, 0xff8055aa),
    ] {
        for format in 0..2 {
            let mut b = Bus::default();
            b.serial_wires.push([3, 4]);
            let base = 0x40025000;
            b.write32(&(), 0x20000000, data).unwrap();
            for (o, v) in [
                (0x508, 1),
                (0x50c, 1),
                (0x518, ratio),
                (0x51c, width),
                (0x524, format),
                (0x538, 0x20000010),
                (0x540, 0x20000000),
                (0x550, 1),
                (0x564, 1),
                (0x568, 2),
                (0x56c, 3),
                (0x570, 4),
                (0x500, 1),
                (0, 1),
                (0x104, 0),
                (0x114, 0),
            ] {
                b.write32(&(), base + o, v).unwrap()
            }
            b.set_now(Tick(1100));
            assert_eq!(b.read32(&(), 0x20000010).unwrap(), expected);
            for o in [0x104, 0x114] {
                assert_eq!(b.read32(&(), base + o).unwrap(), 1)
            }
            b.write32(&(), base + 4, 1).unwrap();
            assert_eq!(b.next_event(), None);
        }
    }
}

// PS v1.1 §§6.11.6–7. Right aligned, short slave slots sign extend.
#[test]
fn i2s_slave() {
    let mut b = Bus::default();
    let base = 0x40025000;
    for (o, v) in [
        (0x504, 1),
        (0x50c, 0),
        (0x508, 1),
        (0x520, 1),
        (0x524, 1),
        (0x538, 0x20000000),
        (0x550, 1),
        (0x564, 1),
        (0x568, 2),
        (0x56c, 3),
        (0x500, 1),
        (0, 1),
    ] {
        b.write32(&(), base + o, v).unwrap()
    }
    b.drive = 14;
    for (lr, v) in [(4, 0x82), (0, 0x12), (4, 0)] {
        for bit in (0..8).rev() {
            b.level = lr | (((v >> bit) & 1) << 3);
            b.inputs();
            b.level |= 2;
            b.inputs();
        }
    }
    assert_eq!(b.read32(&(), 0x20000000).unwrap(), 0x0012ff82);
}

// PS v1.1 §§6.2.1–6.2.6 and Bluetooth Core ah() sample.
#[test]
fn aar_second_irk() {
    let mut b = Bus::default();
    b.ram[16..32].copy_from_slice(&0xec0234a357c8ad05341010a60a397d9bu128.to_be_bytes());
    b.ram[35..41].copy_from_slice(&[0xaa, 0xfb, 0x0d, 0x94, 0x81, 0x70]);
    for (r, v) in [
        (0x500, 3),
        (0x504, 2),
        (0x508, 0x20000000),
        (0x510, 0x20000020),
        (0x514, 0x20000040),
        (0, 1),
    ] {
        b.write32(&(), 0x4000f000 + r, v).unwrap()
    }
    assert_eq!(b.next_event(), Some(Tick(13 * 64)));
    next(&mut b);
    for r in [0x100, 0x104, 0x400] {
        assert_eq!(b.read32(&(), 0x4000f000 + r).unwrap(), 1)
    }
}

// PS v1.1 §§6.4.2–6.4.10, Bluetooth Core Vol 6 Part C LL_START_ENC_RSP.
#[test]
fn ccm_start_enc_rsp() {
    let mut b = Bus::default();
    b.ram[..16].copy_from_slice(&0x99ad1b5226a37e3e058e3b8e27c2c666u128.to_be_bytes());
    b.ram[24..33].copy_from_slice(&[1, 0x24, 0xab, 0xdc, 0xba, 0xbe, 0xba, 0xaf, 0xde]);
    b.ram[40..44].copy_from_slice(&[0x0f, 1, 0, 6]);
    for (r, v) in [
        (0x500, 2),
        (0x504, 0),
        (0x508, 0x20000000),
        (0x50c, 0x20000028),
        (0x510, 0x20000040),
        (0x514, 0x20000080),
        (0x200, 1),
        (0, 1),
    ] {
        b.write32(&(), 0x4000f000 + r, v).unwrap()
    }
    assert_eq!(b.next_event(), Some(Tick(3200)));
    next(&mut b);
    // PS §6.4. ENDKSGEN makes the stream available before CRYPT completes.
    assert_eq!(b.ram[144], 0x9f ^ 6);
    assert_ne!(&b.ram[128..144], &[0; 16]);
    assert_eq!(b.ram[171], 0);
    next(&mut b);
    assert_eq!(&b.ram[64..72], &[15, 5, 0, 0x9f, 0xcd, 0xa7, 0xf4, 0x48]);
    for bad in [false, true] {
        b.ram[71] ^= u8::from(bad);
        for (r, v) in [(0x504, 1), (0x50c, 0x20000040), (0x510, 0x20000028), (0, 1)] {
            b.write32(&(), 0x4000f000 + r, v).unwrap()
        }
        next(&mut b);
        next(&mut b);
        assert_eq!(b.read32(&(), 0x4000f400).unwrap(), u32::from(!bad));
        assert_eq!(&b.ram[40..44], &[15, 1, 0, 6]);
    }
}

// PS v1.1 §§6.20.1–6.20.5, 6.20.15.8. BLE advertising channel 37.
#[test]
fn advertising_exchange() {
    const R: u32 = 0x40001000;
    let board = |tx: bool| {
        let mut s = crate::System::default();
        writes(
            &mut s.bus,
            R,
            &[
                (0x504, 0x20000000),
                (0x508, 2),
                (0x510, 3),
                (0x514, 0x108),
                (0x518, 0x2030025),
                (0x51c, 0x89bed600),
                (0x524, 0x8e),
                (0x530, 1),
                (0x534, 0x103),
                (0x538, 0x100065b),
                (0x53c, 0x555555),
                (0x554, 37),
                (0x650, 1),
                (0x200, 3),
                (if tx { 0 } else { 4 }, 1),
            ],
        );
        assert_eq!(s.bus.next_event(), Some(Tick(2560)));
        s
    };
    let mut tx = board(true);
    let pdu = [0, 6, 1, 2, 3, 4, 5, 6];
    tx.bus.ram[..8].copy_from_slice(&pdu);
    next(&mut tx.bus);
    let air = tx.bus.take_transmissions();
    assert_eq!(
        &air.packets[0].bytes[..7],
        &[0xaa, 0xd6, 0xbe, 0x89, 0x8e, 0x8d, 0xd4]
    );
    for case in 0..5 {
        let mut rx = board(false);
        let mut input = air.clone();
        match case {
            1 => input.packets[0].bytes[15] ^= 1,
            2 => input.packets[0].bytes[2] ^= 1,
            3 => input.packets.push(air.packets[0].clone()),
            4 => input.packets[0].frequency += 1,
            _ => {}
        }
        writes(
            &mut rx.bus,
            R,
            &[
                (0x604, 0x04030201),
                (0x624, 0x0605),
                (0x640, 2),
                (0x560, 16),
                (0x200, 0x53),
            ],
        );
        rx.bus.inject_air(input);
        while rx.bus.next_event().is_some() {
            next(&mut rx.bus)
        }
        assert_eq!(rx.bus.read32(&(), R + 0x130).unwrap(), u32::from(case == 0));
        assert_eq!(
            rx.bus.read32(&(), R + 0x134).unwrap(),
            u32::from(case == 1 || case == 3)
        );
        if case == 0 {
            for o in [0x114, 0x128, 0x11c, 0x410] {
                assert_eq!(rx.bus.read32(&(), R + o).unwrap(), 1)
            }
            assert_eq!(rx.bus.ram[..8], pdu)
        }
    }
}

// PS v1.1 §§6.20.12.1–8, 6.20.15.8. RX -> DISABLED -> TXEN with buffered PACKETPTR.
#[test]
fn ieee_ack() {
    const R: u32 = 0x40001000;
    let setup = |tx: bool| {
        let mut b = Bus::default();
        writes(
            &mut b,
            R,
            &[
                (0x504, 0x20000000),
                (0x508, 5),
                (0x510, 15),
                (0x514, 0x6000008),
                (0x518, 127),
                (0x534, 0x202),
                (0x538, 0x11021),
                (0x544, 192),
                (0x200, if tx { 3 } else { 7 }),
                (if tx { 0 } else { 4 }, 1),
            ],
        );
        assert_eq!(b.next_event(), Some(Tick(130 * 64)));
        b
    };
    let mut a = setup(true);
    a.ram[..5].copy_from_slice(&[6, 0x21, 0, 9, 1]);
    next(&mut a);
    let air = a.take_transmissions();
    let end = air.packets[0].start + air.packets[0].duration;
    let mut b = setup(false);
    b.inject_air(air);
    next(&mut b);
    // PS §§6.20.14.34, 67–68. The board supplies mask polarity and bit order.
    b.configure_mhr_match(true, true);
    writes(&mut b, R, &[(0x644, 0xff090021), (0x648, 0xffffff)]);
    // PS §6.20.12. PHR precedes MAC data and FCS never reaches the buffer.
    b.set_now(Tick(end - 5 * 32 * 64));
    assert_eq!(b.ram[..3], [6, 0x21, 0]);
    assert_eq!(b.read32(&(), R + 0x15c).unwrap(), 0);
    b.ram[0] = 0x80;
    b.ram[16..20].copy_from_slice(&[5, 2, 0, 9]);
    b.write32(&(), R + 0x504, 0x20000010).unwrap();
    b.set_now(Tick(end + 192 * 64));
    assert_eq!(b.read32(&(), R + 0x130).unwrap(), 1);
    assert_eq!(b.read32(&(), R + 0x15c).unwrap(), 1);
    b.write32(&(), R + 0x15c, 0).unwrap();
    assert_eq!(b.read32(&(), R + 0x15c).unwrap(), 0);
    assert_eq!(b.ram[0], 0x80);
    assert_eq!(b.ram[1..5], a.ram[1..5]);
    let ack = b.take_transmissions();
    assert_eq!(ack.packets[0].start, end + 192 * 64);
    assert_eq!(ack.packets[0].bytes[..9], [0, 0, 0, 0, 0xa7, 5, 2, 0, 9]);
}

// PS v1.1 §§6.20.12.3–4 and 6.20.15.11.
#[test]
fn ieee_scan() {
    const R: u32 = 0x40001000;
    let mut b = Bus::default();
    b.inject_air(mimop::air::Medium {
        packets: vec![mimop::air::Packet {
            frequency: 2405,
            mode: 3,
            start: 8320,
            duration: 3 * 8192,
            bytes: vec![],
            level: -52,
        }],
    });
    writes(
        &mut b,
        R,
        &[
            (0x508, 5),
            (0x510, 15),
            (0x664, 1),
            (0x66c, 10 << 8),
            (0x200, 1 << 15),
            (4, 1),
        ],
    );
    next(&mut b);
    assert_eq!(b.next_event(), Some(Tick(8320 + 2 * 8192)));
    next(&mut b);
    assert_eq!(b.read32(&(), R + 0x668).unwrap(), 10);
    for event in [0x148, 0x144] {
        b.write32(&(), R + 44, 1).unwrap();
        next(&mut b);
        assert_eq!(b.read32(&(), R + event).unwrap(), 1)
    }
}

// PS v1.1 §§6.20.1, 6.20.14 and Bluetooth Core Vol 6 Part B §§2.2, 3.3.
#[test]
fn coded_rates() {
    const R: u32 = 0x40001000;
    for (mode, s) in [(5, 8), (6, 2)] {
        let setup = |mode| {
            let mut b = Bus::default();
            writes(
                &mut b,
                R,
                &[
                    (0x504, 0x20000000),
                    (0x510, mode),
                    (0x514, 0x63800108),
                    (0x518, 0x20300ff),
                    (0x51c, 0x89bed600),
                    (0x524, 0x8e),
                    (0x530, 1),
                    (0x534, 0x103),
                    (0x538, 0x100065b),
                    (0x53c, 0x555555),
                    (0x554, 37),
                    (0x200, 1),
                ],
            );
            b
        };
        let mut a = setup(mode);
        a.ram[..4].copy_from_slice(&[2, 2, 8, 9]);
        a.write32(&(), R, 1).unwrap();
        next(&mut a);
        let mut air = a.take_transmissions();
        let p = &mut air.packets[0];
        assert_eq!(p.duration, 64 * (376 + s * (56 + 3)));
        assert_eq!(&p.bytes[..10], &[0x3c; 10]);
        p.bytes[48] ^= 1;
        let mut b = setup(5);
        b.inject_air(air);
        b.write32(&(), R + 4, 1).unwrap();
        while b.next_event().is_some() {
            next(&mut b)
        }
        assert_eq!(b.read32(&(), R + 0x130).unwrap(), 1);
        assert_eq!(b.read32(&(), R + 0x150).unwrap(), u32::from(mode == 6));
        assert_eq!(b.ram[..4], a.ram[..4]);
    }
}

// PS v1.1 §§6.19.2–6.19.10. Program a Thumb function, execute from XIP and erase.
#[test]
fn qspi_xip() {
    const Q: u32 = 0x40029000;
    let mut s = crate::System::default();
    let b = &mut s.bus;
    b.attach_qspi([0xc2, 0x28, 0x17]);
    writes(b, Q, &[(0x544, 128), (0x614, 0x10001), (0x500, 1), (0, 1)]);
    next(b);
    writes(b, Q, &[(0x634, 0x49f)]);
    next(b);
    assert_eq!(b.read32(&(), Q + 0x638).unwrap() & 0xffffff, 0x1728c2);
    b.write32(&(), 0x20000000, 0xbf30202a).unwrap();
    writes(
        b,
        Q,
        &[(0x510, 256), (0x514, 0x20000000), (0x518, 4), (8, 1)],
    );
    next(b);
    writes(
        b,
        Q,
        &[
            (0x540, 256),
            (0x504, 256),
            (0x508, 0x20000004),
            (0x50c, 4),
            (4, 1),
        ],
    );
    next(b);
    assert_eq!(b.read32(&(), 0x20000004).unwrap(), 0xbf30202a);
    assert_eq!(b.read32(&(), 0x12000000).unwrap(), 0xbf30202a);
    writes(b, Q, &[(0x600, 1 << 24)]);
    next(b);
    assert!(b.read32(&(), 0x12000000).is_err());
    writes(b, Q, &[(0x600, 0)]);
    next(b);
    s.tick = Tick(100000);
    s.cpu.set_pc(0x12000000);
    // PS §6.19.5 and §6.19.10.27. FASTREAD includes opcode, address, dummy and data.
    s.run(Tick(100145), |_| {});
    assert_eq!(s.executed, 0);
    s.run(Tick(100147), |_| {});
    assert_eq!(s.halt, None);
    assert_eq!(s.cpu.read_reg(0), 42);
    writes(&mut s.bus, Q, &[(0x51c, 0), (0x520, 0), (12, 1)]);
    next(&mut s.bus);
    assert_eq!(s.bus.read32(&(), 0x12000000).unwrap(), !0);
}

// PS v1.1 §§6.15.2–4, 6.15.7–8. Inject samples referenced to the default gain.
#[test]
fn microphone_frames() {
    const P: u32 = 0x4001d000;
    for mono in [0, 1] {
        let mut b = Bus::default();
        b.push_pdm_frame(123, -200);
        b.push_pdm_frame(456, 200);
        writes(
            &mut b,
            P,
            &[
                (0x500, 1),
                (0x504, 0xa000000),
                (0x508, mono),
                (0x520, 1),
                (0x51c, 80),
                (0x560, 0x20000000),
                (0x564, 2),
                (0, 1),
            ],
        );
        assert_eq!(b.read32(&(), P + 0x100).unwrap(), 1);
        b.write32(&(), P + 0x560, 0x20000010).unwrap();
        assert_eq!(b.next_event(), Some(Tick(4000)));
        next(&mut b);
        if mono == 1 {
            next(&mut b)
        }
        assert_eq!(b.read32(&(), P + 0x108).unwrap(), 1);
        assert_eq!(b.read16(&(), 0x20000000).unwrap(), 123);
        assert_eq!(
            b.read16(&(), 0x20000002).unwrap() as i16,
            if mono == 1 { 456 } else { -2000 }
        );
        b.push_pdm_frame(900, 100);
        b.write32(&(), P + 4, 1).unwrap();
        next(&mut b);
        assert_eq!(b.read32(&(), P + 0x104).unwrap(), 1);
        assert_eq!(b.next_event(), None);
        assert_eq!(
            b.read16(&(), 0x20000010).unwrap(),
            if mono == 1 { 900 } else { 456 }
        );
    }
}

// PS v1.1 §§5.3.3, 6.14.2, 6.14.14.2.
#[test]
fn nfc_wake() {
    let mut b = Bus::default();
    writes(&mut b, 0x40005000, &[(8, 1)]);
    writes(&mut b, 0x40000000, &[(0x500, 1)]);
    assert!(!b.power_transition(false, 0));
    b.set_nfc_field(true);
    assert!(b.power_transition(false, 0));
    assert_eq!(b.read32(&(), 0x40000400).unwrap(), 1 << 19);
    assert_eq!(b.read32(&(), 0x40005410).unwrap(), 0);
}

// PS v1.1 §§6.14.5–8. CRC-A of READ page 4 is 26 ee.
#[test]
fn nfc_select_read() {
    const N: u32 = 0x40005000;
    let mut b = Bus::default();
    writes(&mut b, N, &[(0x590, 0x04010203), (0x200, 1), (8, 1)]);
    b.set_nfc_field(true);
    assert_eq!(b.next_event(), Some(Tick(1280)));
    next(&mut b);
    next(&mut b);
    let exchange = |b: &mut Bus, data: &[u8], bits: usize| {
        assert!(b.inject_nfc(data, bits));
        while b.next_event().is_some() {
            next(b)
        }
        b.take_nfc_frame().unwrap().0
    };
    assert_eq!(exchange(&mut b, &[0x26], 7), [1, 0]);
    assert_eq!(exchange(&mut b, &[0x93, 0x20], 16), [4, 1, 2, 3, 4]);
    let mut select = vec![0x93, 0x70, 4, 1, 2, 3, 4];
    select.extend(Bus::crc_a(&select));
    assert_eq!(exchange(&mut b, &select, 72), [0, 0xfe, 0x51]);
    assert_eq!(b.read32(&(), N + 0x14c).unwrap(), 1);
    writes(&mut b, N, &[(0x510, 0x20000000), (0x514, 16), (0x1c, 1)]);
    assert!(b.inject_nfc(&[0x30, 4, 0x26, 0xee], 32));
    next(&mut b);
    assert_eq!(b.ram[..4], [0x30, 4, 0x26, 0xee]);
    assert_eq!(b.read32(&(), N + 0x40c).unwrap(), 0);
    writes(&mut b, N, &[(0x51c, 16), (12, 1)]);
    while b.next_event().is_some() {
        next(&mut b)
    }
    assert_eq!(b.take_nfc_frame().unwrap().0, [0x30, 4, 0x26, 0xee]);
}

// PS v1.1 §§6.6.2–4 and 6.6.7–8, table 33.
#[test]
fn cryptocell_host() {
    const C: u32 = 0x5002a000;
    let mut b = Bus::default();
    for mode in [2, 0] {
        writes(&mut b, C, &[(0x500, 1)]);
        assert_eq!(b.read32(&(), C + 0x1a60).unwrap(), 2);
        writes(
            &mut b,
            C,
            &[
                (0x1a60, mode),
                (0x1a60, mode ^ 2),
                (0x1a4c, 1),
                (0x1a4c, 0),
                (0x1a38, 2),
            ],
        );
        assert_eq!(b.read32(&(), C + 0x1a60).unwrap(), mode | 256);
        for i in 0..4 {
            assert_eq!(b.read32(&(), C + 0x1a50).unwrap(), 0);
            b.write32(&(), C + 0x1a50 + 4 * i, 0x12340000 + i).unwrap();
        }
        writes(&mut b, C, &[(0x500, 0), (0x500, 1)]);
        assert_eq!(b.read32(&(), C + 0x1a50).unwrap(), 1);
        assert_eq!(b.read32(&(), C + 0x1a4c).unwrap(), 1);
        assert!(b.read32(&(), C + 0x1a54).is_err());
        b.soft_reset();
    }
}

// PS v1.1 §§6.28.1.6, 6.28.2.
#[test]
fn signed_temperature() {
    let mut b = Bus::default();
    for c in [-40., -3.25, 0., 85.] {
        b.set_temperature(c).unwrap();
        writes(&mut b, TEMP, &[(0, 1)]);
        next(&mut b);
        assert_eq!(b.read32(&(), TEMP + 0x508).unwrap() as i32, (c * 4.) as i32);
    }
    assert!(b.set_temperature(86.).is_err());
}

// PS v1.1 §6.17, table 72 names only stopped intervals as safe.
#[test]
fn pwm_ambiguous_clock_transitions() {
    for (tick, reg, v, reason) in [
        (44, 0x504, 0, "counting down"),
        (5, 0x50c, 2, "between counter ticks"),
    ] {
        let mut b = Bus::default();
        writes(
            &mut b,
            PWM,
            &[
                (0x504, 1),
                (0x508, 10),
                (0x520, 0x20000000),
                (0x524, 1),
                (0x500, 1),
                (8, 1),
            ],
        );
        b.set_now(Tick(tick));
        assert!(b.write32(&(), PWM + reg, v).is_err());
        assert!(b.failure.unwrap().contains(reason));
    }
}

// PS v1.1 §§4.3.1–2 and 4.3.9.2. READYNEXT is the permission to buffer a write.
#[test]
fn nvmc_no_write_slot_during_erase() {
    for erase in [0x508, 0x518, 0x514, 0x50c] {
        let mut b = Bus::default();
        writes(
            &mut b,
            NVMC,
            &[
                (0x504, 2),
                (
                    erase,
                    if matches!(erase, 0x514 | 0x50c) {
                        1
                    } else {
                        4096
                    },
                ),
                (0x504, 1),
            ],
        );
        assert_eq!(b.read32(&(), NVMC + 0x408).unwrap(), 0);
        assert!(b.write32(&(), 8192, 0).is_err());
        assert!(b.failure.take().unwrap().contains("READYNEXT"));
        next(&mut b);
        assert_eq!(b.peek(8192, 4), Some(!0));
        assert_eq!(b.read32(&(), NVMC + 0x408).unwrap(), 1);
    }
}

// PS v1.1 §§6.4.5–6.4.6, 6.16.1, 6.20.13. ADDRESS can precede ENDKSGEN.
#[test]
fn radio_ppi_encrypt_decrypt() {
    const R: u32 = 0x40001000;
    let mut tx = Bus::default();
    let mut rx = Bus::default();
    for b in [&mut tx, &mut rx] {
        writes(
            b,
            R,
            &[
                (0x504, 0x20000080),
                (0x510, 3),
                (0x514, 0x100108),
                (0x518, 0x300ff),
                (0x51c, 0x89bed600),
                (0x524, 0x8e),
                (0x530, 1),
                (0x534, 0x103),
                (0x538, 0x100065b),
                (0x53c, 0x555555),
                (0x200, 1),
            ],
        );
    }
    tx.ram[..16].copy_from_slice(&0x99ad1b5226a37e3e058e3b8e27c2c666u128.to_be_bytes());
    tx.ram[24..33].copy_from_slice(&[1, 0x24, 0xab, 0xdc, 0xba, 0xbe, 0xba, 0xaf, 0xde]);
    tx.ram[64..68].copy_from_slice(&[15, 1, 0, 6]);
    writes(
        &mut tx,
        0x4000f000,
        &[
            (0x500, 2),
            (0x504, 0),
            (0x508, 0x20000000),
            (0x50c, 0x20000040),
            (0x510, 0x20000080),
            (0x514, 0x20000100),
            (0x200, 1),
        ],
    );
    writes(&mut tx, PPI, &[(0x500, 1 << 24)]);
    writes(&mut tx, R, &[(0, 1)]);
    while tx.next_event().is_some() {
        next(&mut tx);
        assert!(tx.failure.is_none())
    }
    assert_eq!(&tx.ram[128..136], &[15, 5, 0, 0x9f, 0xcd, 0xa7, 0xf4, 0x48]);
    rx.inject_air(tx.take_transmissions());
    rx.ram[..16].copy_from_slice(&0x99ad1b5226a37e3e058e3b8e27c2c666u128.to_be_bytes());
    rx.ram[24..33].copy_from_slice(&[1, 0x24, 0xab, 0xdc, 0xba, 0xbe, 0xba, 0xaf, 0xde]);
    writes(
        &mut rx,
        0x4000f000,
        &[
            (0x500, 2),
            (0x508, 0x20000000),
            (0x50c, 0x20000080),
            (0x510, 0x20000040),
            (0x514, 0x20000100),
        ],
    );
    writes(&mut rx, PPI, &[(0x500, 3 << 24)]);
    writes(&mut rx, R, &[(4, 1)]);
    while rx.next_event().is_some() {
        next(&mut rx);
        assert!(rx.failure.is_none(), "{:?}", rx.failure)
    }
    assert_eq!(rx.read32(&(), 0x4000f400).unwrap(), 1);
    assert_eq!(&rx.ram[64..68], &[15, 1, 0, 6]);
    assert_eq!(rx.read32(&(), R + 0x130).unwrap(), 1);
}

// PS v1.1 §§6.2.3, 6.16.1, 6.20.11. Resolve before the rest of the payload arrives.
#[test]
fn radio_bcmatch_resolves_first_six_bytes() {
    const R: u32 = 0x40001000;
    let mut tx = Bus::default();
    let mut rx = Bus::default();
    for b in [&mut tx, &mut rx] {
        writes(
            b,
            R,
            &[
                (0x504, 0x20000080),
                (0x510, 3),
                (0x514, 0x100108),
                (0x518, 0x300ff),
                (0x51c, 0x89bed600),
                (0x524, 0x8e),
                (0x530, 1),
                (0x200, 1),
            ],
        );
    }
    tx.ram[128..138].copy_from_slice(&[0x40, 7, 0, 0xaa, 0xfb, 0x0d, 0x94, 0x81, 0x70, 9]);
    writes(&mut tx, R, &[(0, 1)]);
    next(&mut tx);
    rx.inject_air(tx.take_transmissions());
    rx.ram[..16].copy_from_slice(&0xec0234a357c8ad05341010a60a397d9bu128.to_be_bytes());
    writes(
        &mut rx,
        0x4000f000,
        &[
            (0x500, 3),
            (0x508, 0x20000000),
            (0x510, 0x20000080),
            (0x514, 0x20000100),
        ],
    );
    writes(&mut rx, PPI, &[(0x500, 1 << 23)]);
    writes(&mut rx, R, &[(0x560, 64), (0x200, 65), (4, 1)]);
    rx.set_now(Tick(64 * (140 + 40 + 64 + 7) + 4));
    assert_eq!(rx.read32(&(), 0x4000f104).unwrap(), 1);
    assert_eq!(rx.ram[137], 0);
    next(&mut rx);
    assert_eq!(rx.ram[137], 9);
}

// PS v1.1 §§6.4.4, 6.4.9.4. Override affects the current packet only.
#[test]
fn ccm_rate_override() {
    let mut b = Bus::default();
    const C: u32 = 0x4000f000;
    b.ram[65] = 2;
    writes(
        &mut b,
        C,
        &[
            (0x500, 2),
            (0x504, 0),
            (0x508, 0x20000000),
            (0x50c, 0x20000040),
            (0x510, 0x20000080),
            (0x514, 0x20000100),
            (0x51c, 1),
            (0x200, 1),
            (0, 1),
        ],
    );
    next(&mut b);
    b.set_now(Tick(58 * 64));
    writes(&mut b, C, &[(12, 1)]);
    assert_eq!(b.next_event(), Some(Tick(66 * 64)));
    next(&mut b);
    assert_eq!(b.ram[129], 6);
    assert_eq!(b.ram[131], b.ram[272]);
    assert_eq!(b.ram[132], 0);
    b.ram[67] = 0x41;
    b.ram[68] = 0x42;
    assert_eq!(b.next_event(), Some(Tick(70 * 64)));
    next(&mut b);
    assert_eq!(b.ram[131], b.ram[272]);
    assert_eq!(b.ram[132], b.ram[273] ^ 0x42);
    assert_eq!(b.read32(&(), C + 0x504).unwrap(), 0);
}

// PS v1.1 §6.4: lengths 1-4 fail the MIC check, and empty packets always pass it.
#[test]
fn ccm_short_packets() {
    for length in 0..=4u8 {
        let mut b = Bus::default();
        b.ram[40] = 0x0f;
        b.ram[41] = length;
        let ccm = [
            (0x500, 2),
            (0x504, 1),
            (0x508, 0x20000000),
            (0x50c, 0x20000028),
            (0x510, 0x20000040),
            (0x514, 0x20000080),
            (0x200, 1),
            (0, 1),
        ];
        writes(&mut b, 0x4000f000, &ccm);
        next(&mut b);
        next(&mut b);
        assert_eq!(b.read32(&(), 0x4000f108).unwrap(), 0);
        assert_eq!(b.read32(&(), 0x4000f104).unwrap(), 1);
        let pass = b.read32(&(), 0x4000f400).unwrap();
        assert_eq!(pass, u32::from(length == 0), "length {length}");
        assert_eq!(b.ram[64..67], [0x0f, 0, 0]);
    }
}

// PS v1.1 §6.20.1: LENGTH and S1 have a byte each in RAM, and ENDIAN orders each field on air.
#[test]
fn radio_header_fields() {
    const R: u32 = 0x40001000;
    // (PCNF0, ENDIAN, LENGTH and S1 in RAM, header on air with the first bit in bit 0)
    for (pcnf0, endian, ram, header) in [
        (0x10003, 0, [2, 1], vec![0x1a]),
        (0x10003, 1, [2, 1], vec![0x8a]),
        (0x30007, 0, [2, 5], vec![0x82, 0x46]),
        (0x80008, 0, [2, 0xa5], vec![2, 0xa5]),
        (0x80008, 1, [2, 0xa5], vec![2u8.reverse_bits(), 0xa5]),
        (0x20006, 0, [2, 1], vec![2 | 1 << 6]),
        (0x20006, 1, [2, 1], vec![(2u8 << 2 | 1).reverse_bits()]),
    ] {
        let board = |tx: bool| {
            let mut b = Bus::default();
            let setup = [
                (0x504, 0x20000000),
                (0x508, 2),
                (0x514, pcnf0),
                (0x518, 0x20010 | endian << 24),
                (0x51c, 0x12345600),
                (0x524, 0x78),
                (0x530, 1),
                (0x534, 2),
                (0x538, 0x1021),
                (0x53c, 0xffff),
                (0x200, 1),
                (if tx { 0 } else { 4 }, 1),
            ];
            writes(&mut b, R, &setup);
            b
        };
        let mut tx = board(true);
        tx.ram[..4].copy_from_slice(&[ram[0], ram[1], 0x11, 0x22]);
        next(&mut tx);
        let air = tx.take_transmissions();
        let prefix = air.packets[0].bytes.len() - header.len() - 4;
        let bits = (pcnf0 & 15) + (pcnf0 >> 16 & 15);
        assert_eq!(
            air.packets[0].duration,
            64 * ((prefix + 4) as u64 * 8 + u64::from(bits))
        );
        assert_eq!(air.packets[0].bytes[prefix..][..header.len()], header);
        let mut rx = board(false);
        rx.inject_air(air);
        while rx.next_event().is_some() {
            next(&mut rx)
        }
        assert_eq!(rx.read32(&(), R + 0x130).unwrap(), 1);
        assert_eq!(rx.ram[..4], tx.ram[..4]);
    }
}

// PS v1.1 §6.20.2: END marks the last bit of the packet whose preamble was received.
#[test]
fn late_air_batch_keeps_the_packet_in_progress() {
    const R: u32 = 0x40001000;
    let board = |tx: bool, value: u8| {
        let mut b = Bus::default();
        b.ram[0] = value;
        let setup = [
            (0x504, 0x20000000),
            (0x508, 2),
            (0x518, 0x20101),
            (0x51c, 0x12345600),
            (0x524, 0x78),
            (0x530, 1),
            (0x534, 2),
            (0x538, 0x1021),
            (0x53c, 0xffff),
            (0x200, 1),
            (if tx { 0 } else { 4 }, 1),
        ];
        writes(&mut b, R, &setup);
        next(&mut b);
        b
    };
    let first = board(true, 0x5a).take_transmissions();
    let mut second = board(true, 0xa5).take_transmissions();
    let (start, duration) = (first.packets[0].start, first.packets[0].duration);
    second.packets[0].start += 2 * duration;
    let mut rx = board(false, 0);
    rx.inject_air(first);
    rx.set_now(Tick(start + 64));
    rx.inject_air(second);
    rx.set_now(Tick(start + duration));
    assert_eq!(rx.read32(&(), R + 0x10c).unwrap(), 1);
    assert_eq!(rx.read32(&(), R + 0x130).unwrap(), 1);
    assert_eq!(rx.ram[0], 0x5a);
}

// PS v1.1 §6.20.12.1: a frame of length zero has no FRAMESTART. Length 1 cannot hold the CRC.
#[test]
fn ieee_short_frames() {
    const R: u32 = 0x40001000;
    for length in [0, 1, 0x80, 0x81] {
        let mut b = Bus::default();
        let setup = [
            (0x504, 0x20000000),
            (0x508, 5),
            (0x510, 15),
            (0x514, 0x6000008),
            (0x518, 127),
            (0x534, 0x202),
            (0x538, 0x11021),
            (0x200, 1),
            (4, 1),
        ];
        writes(&mut b, R, &setup);
        next(&mut b);
        let start = 130 * 64 + 256;
        b.inject_air(mimop::air::Medium {
            packets: vec![mimop::air::Packet {
                frequency: 2405,
                mode: 15,
                start,
                duration: 8 * 2048,
                bytes: vec![0, 0, 0, 0, 0xa7, length, 0, 0],
                level: -40,
            }],
        });
        b.set_now(Tick(start + 9 * 2048));
        let started = u32::from(length & 127 != 0);
        assert_eq!(b.read32(&(), R + 0x138).unwrap(), started);
        assert_eq!(b.read32(&(), R + 0x130).unwrap(), 0);
        assert_eq!(b.read32(&(), R + 0x134).unwrap(), started);
    }
}

// PS §4.4.1.3, §4.4.1.6–8. Factory words survive reset.
#[test]
fn independent_factory_identity() {
    let mut b = Bus::default();
    b.set_identity(0x1122334455667788, [1, 2, 3, 4, 5, 6], false);
    b.reset();
    for (o, v) in [
        (0x60, 0x55667788),
        (0x64, 0x11223344),
        (0xa0, 0),
        (0xa4, 0x04030201),
        (0xa8, 0xffff0605),
    ] {
        assert_eq!(b.read32(&(), 0x10000000 + o).unwrap(), v);
    }
}

// PS §6.23.6 and CH[n].CONFIG.BURST. A normal scan shares the accumulator.
#[test]
fn scan_oversampling() {
    for burst in [false, true] {
        let mut b = Bus::default();
        b.analog[0] = Some(900);
        b.analog[1] = Some(1800);
        let config = u32::from(burst) << 24;
        writes(
            &mut b,
            ADC,
            &[
                (0x500, 1),
                (0x510, 1),
                (0x518, config),
                (0x520, 2),
                (0x528, config),
                (0x5f4, 1),
                (0x62c, 0x20000000),
                (0x630, if burst { 2 } else { 1 }),
                (0, 1),
                (4, 1),
            ],
        );
        next(&mut b);
        next(&mut b);
        assert_eq!(b.read32(&(), ADC + 0x634).unwrap(), 0);
        next(&mut b);
        if burst {
            next(&mut b);
            next(&mut b);
            assert_eq!(b.peek(0x20000000, 4), Some(512 << 16 | 256));
        } else {
            assert_eq!(b.peek(0x20000000, 2), Some(384));
        }
    }
}

// PS §5.3.1.6. Clearing POFWARN does not release the flash interlock.
#[test]
fn power_failure_hysteresis() {
    let mut b = Bus::default();
    b.set_supply_mv(2390, None);
    writes(&mut b, 0x40000000, &[(0x510, 23)]);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 1);
    b.write32(&(), 0x40000108, 0).unwrap();
    b.write32(&(), 0x4001e504, 1).unwrap();
    b.write32(&(), 0, 0).unwrap();
    assert_eq!(b.peek(0, 4), Some(!0));
    b.set_supply_mv(2420, None);
    b.set_supply_mv(2380, None);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 0);
    b.set_supply_mv(2460, None);
    b.set_supply_mv(2380, None);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 1);
    b.set_supply_mv(3300, None);
    b.write32(&(), 0, 0).unwrap();
    assert_eq!(b.peek(0, 4), Some(0));
}

// PS §§5.3.1.6, 5.3.7.20. VDDH supervision is independent of VDD.
#[test]
fn high_voltage_supply() {
    let mut b = Bus::default();
    b.set_supply_mv(3000, Some(4000));
    assert_eq!(b.read32(&(), 0x40000640).unwrap(), 1);
    b.write32(&(), 0x40000510, 0xd1f).unwrap();
    b.set_supply_mv(3000, Some(3900));
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 1);
}

// PS §5.3.5 table 14. Retained sections are inaccessible until powered again.
#[test]
fn ram_on_sections() {
    for (o, bit, a) in [(0x40000900, 2, 0x20001000), (0x40000980, 32, 0x20038000)] {
        let mut b = Bus::default();
        b.write32(&(), a, 123).unwrap();
        b.write32(&(), o + 4, bit << 16).unwrap();
        b.write32(&(), o + 8, bit).unwrap();
        assert!(b.read32(&(), a).is_err());
        assert!(b.write8(&(), a, 0).is_err());
        b.write32(&(), a - 4, 42).unwrap();
        b.write32(&(), o + 4, bit).unwrap();
        assert_eq!(b.read32(&(), a).unwrap(), 123);
        b.write32(&(), o + 8, bit | bit << 16).unwrap();
        b.write32(&(), o + 4, bit).unwrap();
        assert_eq!(b.read32(&(), a).unwrap(), 0);
    }
}

// PS §6.13 table 58. Inclusive regions and peripheral subregions report two HCLKs later.
#[test]
fn mwu_latency_and_substatus() {
    let mut b = Bus::default();
    let m = 0x40020000;
    writes(
        &mut b,
        m,
        &[
            (0x600, 0x20000001),
            (0x604, 0x20000003),
            (0x6c8, 1 << 8),
            (0x514, 3 | 1 << 25),
        ],
    );
    b.write8(&(), 0x20000003, 42).unwrap();
    b.read32(&(), TIMER + 0x510).unwrap();
    b.set_now(Tick(1));
    assert_eq!(b.read32(&(), m + 0x100).unwrap(), 0);
    b.set_now(Tick(2));
    for (o, v) in [(0x100, 1), (0x104, 0), (0x164, 1), (0x404, 256)] {
        assert_eq!(b.read32(&(), m + o).unwrap(), v);
    }
    b.write32(&(), m + 0x404, 256).unwrap();
    assert_eq!(b.read32(&(), m + 0x404).unwrap(), 0);
}

// PS §6.3, table 23. The final write arms protection two cycles later.
#[test]
fn acl_activation_and_reset() {
    use mimop_cortex_m::v7m::elf::ElfTarget;
    let mut b = Bus::default();
    b.load_flash(4096, &[42]);
    writes(
        &mut b,
        0x4001e800,
        &[(4, 0), (4, 4096), (0, 4096), (0, 0), (8, 3)],
    );
    b.set_now(Tick(1));
    assert_eq!(b.read8(&(), 4096).unwrap(), 42);
    b.set_now(Tick(2));
    assert!(b.read8(&(), 4096).is_err());
    assert_eq!(b.peek(4096, 1), Some(0));
    assert!(b.read8(&(), 8192).is_ok());
    b.write32(&(), 0x4001e504, 2).unwrap();
    assert!(b.write32(&(), 0x4001e508, 4096).is_err());
    b.reset();
    assert_eq!(b.read8(&(), 4096).unwrap(), 42);
}

// PS §§4.8.5, 5.4.3.24. SWO shares TRACEDATA0. TRACECLK divides port speed by two.
#[test]
fn trace_mux_clock() {
    let mut b = Bus::default();
    b.write32(&(), 0x4000055c, 1 << 16).unwrap();
    assert_ne!(b.selected_functions(32), 1);
    assert_eq!(b.selected_functions(7), 1);
    b.write32(&(), 0x4000055c, (2 << 16) | 1).unwrap();
    for pin in [7, 11, 12, 32, 41] {
        assert_eq!(b.selected_functions(pin), 2)
    }
    b.set_now(Tick(4));
    assert_ne!(b.outputs().1 & 128, 0);
    b.set_now(Tick(8));
    assert_eq!(b.outputs().1 & 128, 0);
    b.soft_reset();
    assert_eq!(b.read32(&(), 0x4000055c).unwrap(), 0x20001);
}

// PS §6.6 and nRF52840 SVD CC_RNG.EHR_DATA, CC_HOST_RGF.IRR.
#[test]
fn cc310_entropy_interrupt() {
    let mut b = Bus::default();
    let c = 0x5002a000;
    assert!(!b.supply_cc310_entropy([0; 6]));
    writes(
        &mut b,
        c,
        &[
            (0x500, 1),
            (0x11c4, 1),
            (0x1130, 528),
            (0x1100, 62),
            (0x112c, 1),
        ],
    );
    assert_eq!(b.cc310_sampling(), Some((0, 528)));
    assert!(b.supply_cc310_entropy([1, 2, 3, 4, 5, 6]));
    for (o, v) in [
        (0x1104, 1),
        (0x1110, 1),
        (0x1a00, 1024),
        (0x1114, 1),
        (0x1128, 6),
    ] {
        assert_eq!(b.read32(&(), c + o).unwrap(), v);
    }
    writes(&mut b, c, &[(0x1108, 1), (0x1a08, 1024)]);
    assert_eq!(b.read32(&(), c + 0x1a00).unwrap(), 0);
}

// PS §§6.14.7–8, figure 65. NVB 0x23 supplies three low UID bits.
#[test]
fn nfc_partial_select_grid() {
    let mut b = Bus::default();
    let n = 0x40005000;
    writes(
        &mut b,
        n,
        &[
            (0x590, 0x04010203),
            (0x50c, 3),
            (0x504, 129),
            (0x200, 1),
            (8, 1),
        ],
    );
    b.set_nfc_field(true);
    next(&mut b);
    next(&mut b);
    assert!(b.inject_nfc(&[0x93, 0x23, 4], 19));
    let eof = b.next_event().unwrap().0;
    next(&mut b);
    assert_eq!(
        b.next_event(),
        Some(Tick(eof + ((256 + 84u64) * 1600).div_ceil(339)))
    );
    next(&mut b);
    next(&mut b);
    assert_eq!(b.take_nfc_frame(), Some((vec![32, 64, 96, 128, 0], 37)));
}

// PS §§6.20.12.4 and 6.20.14.73. Peaks have to exceed the threshold.
#[test]
fn cca_correlator() {
    let mut b = Bus::default();
    let r = 0x40001000;
    writes(&mut b, r, &[(0x510, 15), (0x66c, 0x022d0001), (4, 1)]);
    next(&mut b);
    writes(&mut b, r, &[(44, 1)]);
    for peak in [45, 46, 45] {
        b.cca_peak(peak);
        assert_eq!(b.read32(&(), r + 0x148).unwrap(), 0);
    }
    b.cca_peak(47);
    assert_eq!(b.read32(&(), r + 0x148).unwrap(), 1);
    assert_eq!(b.next_event(), None);
}

// PS §§6.19.2–4, 6.19.10.30–31. ERASESTART asserts READY before NOR WIP clears.
#[test]
fn qspi_wip_and_extended_address() {
    let mut b = Bus::default();
    b.attach_qspi([0xc2, 0x28, 0x19]);
    b.set_nor_timings(100, [10000, 20000, 30000]);
    let q = 0x40029000;
    writes(
        &mut b,
        q,
        &[(0x544, 64), (0x624, 0x10000b7), (0x500, 1), (0, 1)],
    );
    next(&mut b);
    b.write32(&(), 0x20000000, 0).unwrap();
    writes(
        &mut b,
        q,
        &[
            (0x510, 0x1000000),
            (0x51c, 0x1000000),
            (0x540, 0x1000000),
            (0x514, 0x20000000),
            (0x518, 4),
            (8, 1),
        ],
    );
    next(&mut b);
    assert_eq!(b.read32(&(), 0x12000000).unwrap(), 0);
    writes(&mut b, q, &[(12, 1)]);
    next(&mut b);
    let done = b.next_event().unwrap();
    writes(&mut b, q, &[(0x634, 0x205)]);
    next(&mut b);
    assert_eq!(b.read32(&(), q + 0x638).unwrap() & 1, 1);
    b.set_now(done);
    assert_eq!(b.read32(&(), 0x12000000).unwrap(), !0);
    // PS §6.19 figures 101–104. PP2O keeps all four address bytes.
    b.write32(&(), 0x20000000, 0x12345678).unwrap();
    writes(&mut b, q, &[(0x544, 72), (8, 1)]);
    next(&mut b);
    assert_eq!(b.read32(&(), 0x12000000).unwrap(), 0x12345678);
    writes(&mut b, q, &[(0x540, 0)]);
    assert_eq!(b.read32(&(), 0x12000000).unwrap(), !0);
}

// PS §§6.4.9.17–18. KSGEN needs space for the configured maximum even before CRYPT.
#[test]
fn ccm_extended_scratch_range() {
    let mut b = Bus::default();
    let c = 0x4000f000;
    writes(
        &mut b,
        c,
        &[
            (0x500, 2),
            (0x504, 1 << 24),
            (0x508, 0x20000000),
            (0x518, 128),
            (0x514, 0x2003ff74),
        ],
    );
    assert!(b.write32(&(), c, 1).is_err());
    writes(&mut b, c, &[(0x514, 0x2003ff70), (0, 1)]);
}

// PS §§4.5.1.8, 5.3.1.3 and 5.3.8.2. REG0 needs 300 mV headroom.
#[test]
fn high_voltage_regulator() {
    let mut b = Bus::default();
    b.set_vddh_mv(5000).unwrap();
    assert_eq!(b.regulators(), (1800, Some(false), false));
    writes(&mut b, 0x40000000, &[(0x578, 1), (0x580, 1)]);
    assert_eq!(b.regulators(), (1800, Some(true), true));
    b.write32(&(), 0x4001e504, 1).unwrap();
    b.write32(&(), 0x10001304, 5).unwrap();
    next(&mut b);
    b.reset();
    assert_eq!(b.regulators(), (3300, Some(false), false));
    assert!(b.set_vddh_mv(3500).is_err());
}

// PS §§4.5.1.8, 5.3.1.1, 5.3.1.3 and 5.3.8.2. VDDH feeds REG0, and REGOUT0 selects VDD.
#[test]
fn regout0_selects_vdd_in_high_voltage_mode() {
    let mut b = Bus::default();
    b.set_vddh_mv(5000).unwrap();
    assert_eq!(b.regulators().0, 1800); // Erased REGOUT0 selects its 1.8 V default.

    writes(&mut b, NVMC, &[(0x504, 1)]);
    b.write32(&(), 0x10001304, 5).unwrap();
    next(&mut b);
    b.reset();
    assert_eq!(b.regulators().0, 3300);
}

// PS §4.3.8 and §4.3.9.11–13. Placement is supplied by the board.
#[test]
fn profile_loop_and_invalidate() {
    use mimop::debug::DebugTarget;
    let mut s = crate::system::System::default();
    s.write_memory(0, &[254, 231]);
    s.bus.direct_mapped_icache(16).unwrap();
    s.bus.write32(&(), NVMC + 0x540, 257).unwrap();
    s.run_until_stop(Tick(5));
    assert_eq!(s.bus.read32(&(), NVMC + 0x548).unwrap(), 4);
    assert_eq!(s.bus.read32(&(), NVMC + 0x54c).unwrap(), 1);
    s.bus.write32(&(), NVMC + 0x548, u32::MAX).unwrap();
    s.bus.write32(&(), NVMC + 0x540, 0).unwrap();
    s.bus.write32(&(), NVMC + 0x540, 257).unwrap();
    s.run_until_stop(Tick(8));
    assert_eq!(s.bus.read32(&(), NVMC + 0x548).unwrap(), u32::MAX);
    assert_eq!(s.bus.read32(&(), NVMC + 0x54c).unwrap(), 2);
}

// PS §§5.3.1.6 and 5.4.1. Supply changes while HFCLK is off are sampled on wake.
#[test]
fn sleeping_power_fail() {
    let mut b = Bus::default();
    b.write32(&(), 0x40000510, 0x1f).unwrap();
    b.cpu_sleep(true);
    b.set_supply_mv(2500, None);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 0);
    b.cpu_sleep(false);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 1);
}

// PS §6.6, nrf-pac 0.4 CC_AES, CC_CTL, CC_MISC, CC_DIN and CC_DOUT.
// FIPS 197 Appendix C.1, with AES_KEY_0[0] holding bits 31:0.
#[test]
fn cc310_aes_dma() {
    let mut b = Bus::default();
    b.ram[..16].copy_from_slice(&0x00112233445566778899aabbccddeeffu128.to_be_bytes());
    b.write32(&(), 0x5002a500, 1).unwrap();
    let c = 0x5002b000;
    writes(
        &mut b,
        c,
        &[
            (0x810, 1),
            (0x820, 1),
            (0x900, 1),
            (0x4c0, 0),
            (0x400, 0x0c0d0e0f),
            (0x404, 0x08090a0b),
            (0x408, 0x04050607),
            (0x40c, 0x00010203),
            (0xd28, 0x20000020),
            (0xd2c, 16),
            (0xc28, 0x20000000),
            (0xc2c, 16),
        ],
    );
    assert_eq!(
        b.ram[32..48],
        0x69c4e0d86a7b0430d8cdb78070b4c55au128.to_be_bytes()
    );
    assert_eq!(b.read32(&(), c + 0x910).unwrap(), 0);
    assert_eq!(b.read32(&(), c + 0xa00).unwrap(), 0xc0);
}

// PS §6.6, CC_AES CBC mode. NIST SP 800-38A F.2.1.
#[test]
fn cc310_cbc_in_place() {
    let mut b = Bus::default();
    b.write32(&(), 0x5002a500, 1).unwrap();
    let c = 0x5002b000;
    writes(
        &mut b,
        c,
        &[
            (0x810, 1),
            (0x820, 1),
            (0x900, 1),
            (0x4c0, 4),
            (0xd28, 0x20000000),
            (0xc28, 0x20000000),
        ],
    );
    for (offset, word) in [
        (0x400, 0x2b7e151628aed2a6abf7158809cf4f3cu128),
        (0x440, 0x000102030405060708090a0b0c0d0e0f),
    ] {
        for i in 0..4 {
            b.write32(&(), c + offset + 4 * i, (word >> (32 * i)) as u32)
                .unwrap();
        }
    }
    b.ram[..16].copy_from_slice(&0x6bc1bee22e409f96e93d7e117393172au128.to_be_bytes());
    b.ram[16..32].copy_from_slice(&0xae2d8a571e03ac9c9eb76fac45af8e51u128.to_be_bytes());
    writes(&mut b, c, &[(0xd2c, 32), (0xc2c, 32)]);
    assert_eq!(
        b.ram[..16],
        0x7649abac8119b246cee98e9b12e9197du128.to_be_bytes()
    );
    assert_eq!(
        b.ram[16..32],
        0x5086cb9b507219ee95db113a917678b2u128.to_be_bytes()
    );
}

// PS §4.5.1.5 and nrf-pac 0.4 nrf52840.svd APPROTECT, UICR.APPROTECT.PALL.
#[test]
fn software_approtect_until_reset() {
    let mut b = Bus::default();
    b.write32(&(), 0x4001e504, 1).unwrap();
    b.write32(&(), 0x10001208, 0xffffff5a).unwrap();
    b.reset();
    assert!(b.protected());
    b.write32(&(), 0x40000558, 0x5a).unwrap();
    assert!(!b.protected());
    b.write32(&(), 0x40000550, 0).unwrap();
    b.write32(&(), 0x40000558, 0x5a).unwrap();
    assert!(b.protected());
    b.reset();
    assert_eq!(b.read32(&(), 0x40000550).unwrap(), u32::MAX);
    assert_eq!(b.read32(&(), 0x40000558).unwrap(), 0);
}

// PS §5.3.5 table 14 and §6.7. Gate the destination after STARTECB.
#[test]
fn dma_observes_power_at_writeback() {
    let mut b = Bus::default();
    writes(&mut b, 0x4000e000, &[(0x504, 0x20000fe0), (0, 1)]);
    writes(&mut b, 0x40000900, &[(4, 2 << 16), (8, 2)]);
    next(&mut b);
    assert!(b.failure.is_some());
    assert_eq!(&b.ram[4096..4112], &[0; 16]);
}

// PS §6.20.1. Use the first bit of each payload byte as the DMA sampling point.
#[test]
fn radio_tx_samples_bytes_in_order() {
    let mut b = Bus::default();
    writes(
        &mut b,
        0x40001000,
        &[(0x504, 0x20000000), (0x518, 0x30202), (0x200, 1), (0, 1)],
    );
    next(&mut b);
    b.ram[..2].copy_from_slice(&[1, 2]);
    next(&mut b);
    b.ram[..2].copy_from_slice(&[3, 4]);
    while b.next_event().is_some() {
        next(&mut b)
    }
    assert_eq!(&b.take_transmissions().packets[0].bytes[5..], &[1, 4]);
}

// PS §6.14.7 figure 65. Compare the last significant bit of REQA and WUPA.
#[test]
fn nfc_delay_origin() {
    for (request, offset) in [(0x26, 20u64), (0x52, 84)] {
        let mut b = Bus::default();
        b.set_nfc_field(true);
        writes(&mut b, 0x40005000, &[(0x504, 128), (0, 1)]);
        next(&mut b);
        assert!(b.inject_nfc(&[request], 7));
        let eof = b.next_event().unwrap().0;
        next(&mut b);
        assert_eq!(
            b.next_event(),
            Some(Tick(eof + ((128 + offset) * 1600).div_ceil(339)))
        );
    }
}

// PS §§6.19.6, 6.19.10.27. Sample CINSTR opcode on PSEL.IO0.
#[test]
fn qspi_opcode_on_pads() {
    for mode in [0u32, 1] {
        let mut b = Bus::default();
        b.attach_qspi([0xc2, 0x28, 0x17]);
        writes(
            &mut b,
            0x40029000,
            &[
                (0x524, 5),
                (0x528, 6),
                (0x530, 7),
                (0x534, 8),
                (0x600, mode << 25),
                (0x500, 1),
                (0, 1),
            ],
        );
        b.set_now(Tick(32));
        assert_ne!(b.outputs().1 & 64, 0);
        b.write32(&(), 0x40029634, 0x49f).unwrap();
        let mut opcode = 0;
        for i in 0..8 {
            b.set_now(Tick(33 + 2 * i));
            let (dir, out) = b.outputs();
            assert_eq!(dir & 0xe0, 0xe0);
            assert_eq!((out >> 5) & 3, u64::from(1 - mode));
            opcode = opcode * 2 + ((out >> 7) & 1);
        }
        assert_eq!(opcode, 0x9f);
        b.set_now(Tick(96));
        assert_ne!(b.outputs().1 & 64, 0);
    }
}

// PS §6.6, nrf-pac 0.4.0 nrf52840.svd CRYPTOCELL.ENABLE, CC_MISC.DMA_CLK,
// CC_CTL.CRYPTO_CTL, CC_DIN.SRC_MEM_ADDR, CC_DOUT.DST_MEM_ADDR.
pub(crate) const CC: u32 = 0x5002b000;
pub(crate) fn cc_engine(mode: u32, clock: u32) -> Bus {
    let mut b = Bus::default();
    b.write32(&(), 0x5002a500, 1).unwrap();
    writes(
        &mut b,
        CC,
        &[
            (clock, 1),
            (0x820, 1),
            (0x900, mode),
            (0xc28, 0x20000000),
            (0xd28, 0x20000100),
        ],
    );
    b
}
// nrf52840.svd CC_MISC.AES_CLK, CC_AES.AES_CONTROL, AES_KEY_0, AES_CTR,
// AES_CMAC_INIT, AES_CMAC_SIZE0_KICK, AES_IV_0, CC_DIN/CC_DOUT MEM_SIZE.
// NIST SP 800-38A F.1.2, F.5.1 and RFC 4493 examples 1 and 2.
#[test]
fn cc310_modes() {
    let mut b = cc_engine(1, 0x810);
    for (base, v) in [
        (0x400, 0x2b7e151628aed2a6abf7158809cf4f3cu128),
        (0x460, 0xf0f1f2f3f4f5f6f7f8f9fafbfcfdfeff),
    ] {
        for i in 0..4 {
            b.write32(&(), CC + base + 4 * i, (v >> (32 * i)) as u32)
                .unwrap();
        }
    }
    let plain = 0x6bc1bee22e409f96e93d7e117393172au128;
    for (control, input, result) in [
        (1, 0x3ad77bb40d7a3660a89ecaf32466ef97u128, plain),
        (8, plain, 0x874d6191b620e3261bef6864990db6ce),
    ] {
        b.ram[..16].copy_from_slice(&input.to_be_bytes());
        writes(&mut b, CC, &[(0x4c0, control), (0xd2c, 16), (0xc2c, 16)]);
        assert_eq!(b.ram[256..272], result.to_be_bytes());
    }
    for (n, tag) in [
        (0, 0xbb1d6929e95937287fa37d129b756746u128),
        (16, 0x070a16b46b4d4144f79bdd9dd04a287c),
    ] {
        writes(&mut b, CC, &[(0x4c0, 28), (0x47c, 1)]);
        if n == 0 {
            b.write32(&(), CC + 0x524, 1).unwrap()
        } else {
            b.write32(&(), CC + 0xc2c, n).unwrap()
        }
        for i in 0..4 {
            assert_eq!(
                b.read32(&(), CC + 0x440 + i * 4).unwrap(),
                (tag >> (i * 32)) as u32
            );
        }
    }
}

// PS §6.6.1. RFC 3610 packet 1 through nrf52840.svd CC_MISC.AES_CLK,
// CC_AES.AES_KEY_0, AES_CONTROL, AES_IV_0, AES_CTR and CC_DIN/CC_DOUT memory sizes.
#[test]
fn cc310_ccm() {
    let mut b = cc_engine(1, 0x810);
    let nonce = 0x00000003020100a0a1a2a3a4a5u128;
    for (base, v) in [
        (0x400, 0xc0c1c2c3c4c5c6c7c8c9cacbcccdcecfu128),
        (0x460, 1 << 120 | nonce << 16),
    ] {
        for i in 0..4 {
            b.write32(&(), CC + base + 4 * i, (v >> (32 * i)) as u32)
                .unwrap();
        }
    }
    b.ram[..16].copy_from_slice(&(0x59 << 120 | nonce << 16 | 23).to_be_bytes());
    b.ram[17] = 8;
    for i in 0..8 {
        b.ram[18 + i] = i as u8;
    }
    for i in 0..23 {
        b.ram[32 + i] = (i + 8) as u8;
    }
    writes(&mut b, CC, &[(0x4c0, 12), (0xc2c, 64)]);
    for i in 0..2 {
        let word = b.read32(&(), CC + 0x44c - 4 * i).unwrap();
        b.ram[16 + 4 * i as usize..20 + 4 * i as usize].copy_from_slice(&word.to_be_bytes());
    }
    writes(
        &mut b,
        CC,
        &[(0x4c0, 8), (0xc28, 0x20000010), (0xd2c, 39), (0xc2c, 39)],
    );
    assert_eq!(b.ram[256..264], 0x17e8d12cfdf926e0u64.to_be_bytes());
    assert_eq!(
        b.ram[272..288],
        0x588c979a61c663d2f066d0c2c0f98980u128.to_be_bytes()
    );
    assert_eq!(b.ram[288..295], [0x6d, 0x5f, 0x6b, 0x61, 0xda, 0xc3, 0x84]);
}

// PS §6.6.1. RFC 8439 §2.8. nrf52840.svd CC_CHACHA.CHACHA_{KEY,IV,CONTROL,
// POLY1305_KEY}, CC_MISC.{CHACHA_CLK,PKA_CLK}, CC_DIN/CC_DOUT memory sizes,
// CC_PKA.MEMORY_MAP, PKA_L, OPCODE and PKA_SRAM_{WADDR,WDATA,RADDR,RDATA}.
#[test]
fn cc310_chacha_poly1305() {
    let mut b = cc_engine(16, 0x858);
    for i in 0..8 {
        b.write32(&(), CC + 0x388 + i * 4, 0x83828180 + i * 0x04040404)
            .unwrap();
    }
    writes(
        &mut b,
        CC,
        &[
            (0x3a8, 0x03020100),
            (0x3ac, 0x07060504),
            (0x380, 0x406),
            (0xd2c, 16),
            (0xc2c, 16),
        ],
    );
    assert_eq!(
        b.ram[256..272],
        0x08220bf1a503745377eb2459b2d5286cu128.to_be_bytes()
    );
    let mut k = [0; 8];
    for (i, x) in k.iter_mut().enumerate() {
        *x = b.read32(&(), CC + 0x3c4 + i as u32 * 4).unwrap();
    }
    writes(
        &mut b,
        CC,
        &[
            (0x81c, 1),
            (0x90, 160),
            (0, 0),
            (4, 6),
            (8, 12),
            (12, 18),
            (0xd4, 0),
        ],
    );
    for word in [
        0xfffffffb,
        !0,
        !0,
        !0,
        3,
        0,
        k[0] & 0xfffffff,
        k[1] & 0xffffffc,
        k[2] & 0xffffffc,
        k[3] & 0xffffffc,
    ] {
        b.write32(&(), CC + 0xd8, word).unwrap();
    }
    let ciphertext = b.ram[256..272]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect::<Vec<_>>();
    for block in [&ciphertext[..], &[0, 0, 16, 0]] {
        b.write32(&(), CC + 0xd4, 12).unwrap();
        for &word in block.iter().chain([1].iter()) {
            b.write32(&(), CC + 0xd8, word).unwrap();
        }
        writes(
            &mut b,
            CC,
            &[
                (0x80, 6 << 27 | 3 << 18 | 2 << 12 | 3 << 6),
                (0x80, 17 << 27 | 3 << 18 | 1 << 12 | 3 << 6),
            ],
        );
    }
    b.write32(&(), CC + 0xd4, 12).unwrap();
    for &word in k[4..].iter().chain([0].iter()) {
        b.write32(&(), CC + 0xd8, word).unwrap();
    }
    writes(
        &mut b,
        CC,
        &[(0x80, 4 << 27 | 3 << 18 | 2 << 12 | 3 << 6), (0xe4, 18)],
    );
    let tag: [u32; 4] = std::array::from_fn(|_| b.read32(&(), CC + 0xdc).unwrap());
    assert_eq!(
        *tag.map(u32::to_le_bytes).as_flattened(),
        0x52528decde26135277440fc868f29e54u128.to_be_bytes()
    );
}

// PS §§6.15.2–4, 6.15.8.1. A caller-supplied unit tap isolates both clock edges.
#[test]
fn pdm_edges_and_delay() {
    let mut b = Bus::default();
    b.set_pdm_filter(&[1.0]).unwrap();
    writes(
        &mut b,
        0x4001d000,
        &[
            (0x540, 5),
            (0x544, 6),
            (0x500, 1),
            (0x504, 0x0a000000),
            (0x520, 1),
            (0x560, 0x20000000),
            (0x564, 2),
            (0, 1),
        ],
    );
    assert_eq!(b.next_event(), Some(Tick(25)));
    next(&mut b);
    assert_ne!(b.outputs().1 & 32, 0);
    b.set_now(Tick(320000));
    assert_eq!(b.read32(&(), 0x20000000).unwrap(), 0);
    b.set_now(Tick(324000));
    assert_eq!(b.read32(&(), 0x20000000).unwrap(), 0x80008000);
}

// PS §§5.3.1.6, 5.4. A listening UART needs HFCLK even between frames.
#[test]
fn sleeping_uart_keeps_pof() {
    let mut b = Bus::default();
    writes(&mut b, 0x40002000, &[(0x514, 8), (0x500, 4), (0, 1)]);
    b.write32(&(), 0x40000510, 0x1f).unwrap();
    b.cpu_sleep(true);
    b.set_supply_mv(2500, None);
    assert_eq!(b.read32(&(), 0x40000108).unwrap(), 1);
}

// PS §5.3.5 table 14 also applies to the peer's preview of pending DMA.
#[test]
fn radio_preview_requires_power() {
    let mut b = Bus::default();
    writes(
        &mut b,
        0x40001000,
        &[(0x504, 0x20000000), (0x518, 0x30202), (0x200, 1), (0, 1)],
    );
    next(&mut b);
    b.write32(&(), 0x40000908, 1).unwrap();
    assert!(b.take_transmissions().packets.is_empty());
    assert!(b.failure.is_some());
}

// PS §§6.20.12.4 and 6.20.14.73. A frame can arrive after CCASTART.
#[test]
fn cca_mid_scan() {
    const R: u32 = 0x40001000;
    for mode in 0..5 {
        let mut b = Bus::default();
        writes(
            &mut b,
            R,
            &[(0x508, 5), (0x510, 15), (0x66c, mode | 9 << 8), (4, 1)],
        );
        next(&mut b);
        writes(&mut b, R, &[(44, 1)]);
        b.inject_air(mimop::air::Medium {
            packets: vec![mimop::air::Packet {
                frequency: 2405,
                mode: 3,
                start: 9000,
                duration: 4000,
                bytes: vec![],
                level: -52,
            }],
        });
        assert_eq!(
            b.next_event(),
            Some(Tick(if mode == 4 { 9001 } else { 8320 + 8192 }))
        );
        next(&mut b);
        assert_eq!(
            b.read32(&(), R + 0x148).unwrap(),
            u32::from(matches!(mode, 0 | 3 | 4))
        );
    }
}

// PS §6.6 and nrf52840.svd CC_DIN.DIN_CPU_DATA, DIN_WRITE_ALIGN and CC_DOUT.DOUT_READ_ALIGN.
#[test]
fn cc310_cpu_fifo() {
    let mut b = Bus::default();
    b.write32(&(), 0x5002a500, 1).unwrap();
    writes(
        &mut b,
        CC,
        &[(0x820, 1), (0x900, 0), (0xc48, 5), (0xc00, 0x44332211)],
    );
    assert_eq!(b.read32(&(), CC + 0xd50).unwrap(), 1);
    writes(&mut b, CC, &[(0xc4c, 1), (0xc00, 0xff55)]);
    assert_eq!(b.read32(&(), CC + 0xd50).unwrap(), 0);
    assert_eq!(b.read32(&(), CC + 0xc00).unwrap(), 0x44332211);
    b.write32(&(), CC + 0xd44, 1).unwrap();
    assert_eq!(b.read32(&(), CC + 0xc00).unwrap(), 0x55);
    assert_eq!(b.read32(&(), CC + 0xd50).unwrap(), 1);
}

// PS §6.6 and nrf52840.svd CC_CTL.CRYPTO_CTL. Parallel HASH sees plaintext.
#[test]
fn cc310_hash_flows() {
    for mode in [2, 3, 10] {
        let mut b = cc_engine(mode, 0x810);
        b.ram[..16].fill(0);
        writes(
            &mut b,
            CC,
            &[
                (0x818, 1),
                (0x7c0, 2),
                (0x684, 1),
                (0x400, 0),
                (0x404, 0),
                (0x408, 0),
                (0x40c, 0),
                (0xd2c, if mode == 10 { 32 } else { 16 }),
                (0xc2c, 16),
            ],
        );
        let first = if mode == 3 { 0x374708ff } else { 0x55807554 };
        assert_eq!(b.read32(&(), CC + 0x65c).unwrap(), first);
        assert_eq!(&b.ram[..16], &[0; 16]);
        if mode == 10 {
            assert_eq!(&b.ram[256..260], &first.to_be_bytes());
        }
        if mode == 3 {
            assert_eq!(&b.ram[256..260], &[0x66, 0xe9, 0x4b, 0xd4]);
        }
    }
}

// PS §6.6 and nrf52840.svd CC_DIN/CC_DOUT SRC_SRAM_SIZE, DST_SRAM_SIZE, ENDIANNESS.
#[test]
fn cc310_rng_sram_dma() {
    let mut b = Bus::default();
    b.write32(&(), 0x5002a500, 1).unwrap();
    b.ram[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    writes(
        &mut b,
        CC,
        &[
            (0x820, 1),
            (0xd30, 16),
            (0xd3c, 1),
            (0xd34, 8),
            (0xc28, 0x20000000),
            (0xc2c, 8),
            (0xd28, 0x20000010),
            (0xd2c, 8),
            (0xc30, 16),
            (0xc34, 8),
            (0xd28, 0x20000020),
            (0xd2c, 8),
            (0xc3c, 1),
            (0xc34, 8),
        ],
    );
    assert_eq!(&b.ram[16..24], &[4, 3, 2, 1, 8, 7, 6, 5]);
    assert_eq!(&b.ram[32..40], &b.ram[..8]);
    for r in [0xc38, 0xd38] {
        assert_eq!(b.read32(&(), CC + r).unwrap(), 0);
    }
}

// nRF52840 PS v1.1 §§6.11.2–7. EasyDMA packs the left halfword first.
#[test]
fn i2s_audio_samples() {
    use mimop::components::audio::AudioSample;
    let mut b = Bus::default();
    b.audio_port()
        .enqueue(AudioSample {
            tick: Tick(0),
            channel: 0,
            value: -2,
        })
        .unwrap();
    b.write32(&(), 0x20000000, 0x7fff8000).unwrap();
    for (o, v) in [
        (0x508, 1),
        (0x50c, 1),
        (0x518, 0),
        (0x538, 0x20000010),
        (0x540, 0x20000000),
        (0x550, 1),
        (0x500, 1),
        (0, 1),
    ] {
        b.write32(&(), 0x40025000 + o, v).unwrap();
    }
    b.set_now(Tick(512));
    assert_eq!(b.read32(&(), 0x20000010).unwrap(), 0xfffe);
    let port = b.audio_port();
    assert_eq!(
        port.take(),
        Some(AudioSample {
            tick: Tick(248),
            channel: 0,
            value: -32768
        })
    );
    assert_eq!(
        port.take(),
        Some(AudioSample {
            tick: Tick(504),
            channel: 1,
            value: 32767
        })
    );
}

// nRF52840 PS v1.1 §6.11. CONFIG.RXEN, TXEN and MCKEN are independent one-bit registers.
#[test]
fn i2s_enable_registers() {
    let mut b = Bus::default();
    for (a, reset) in [(0x40025508, 0), (0x4002550c, 1), (0x40025510, 1)] {
        assert_eq!(b.read32(&(), a).unwrap(), reset);
        b.write32(&(), a, 1 - reset).unwrap();
        assert_eq!(b.read32(&(), a).unwrap(), 1 - reset);
        b.write32(&(), a, 0x100).ok();
        assert!(b.failure.take().is_some());
        assert_eq!(b.read32(&(), a).unwrap(), 1 - reset);
    }
}
