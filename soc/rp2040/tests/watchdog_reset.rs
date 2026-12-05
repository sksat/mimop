use essiun_core::bus::BusAccessor;
use essiun_core::debug::DebugTarget;
use essiun_rp2040::bus::{MasterId, WriteKind};
use essiun_rp2040::errata::RP2040_E1;
use essiun_rp2040::system::Rp2040System;

fn spin() -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.bus
        .write16(&MasterId::Cpu0, 0x2000_0000, 0xe7fe)
        .unwrap();
    sys.core0.cpu.pc = 0x2000_0000;
    sys.set_boot_params(0x2000_0000, 0x2000_1000, 0);
    sys
}

#[test]
fn watchdog_timeout_and_run_pin_contract() {
    let mut sys = Rp2040System::new();
    sys.bus
        .write16(&MasterId::Cpu0, 0x2000_0000, 0xe7fe)
        .unwrap();
    sys.core0.cpu.pc = 0x2000_0000;
    sys.set_boot_params(0x2000_0000, 0x2000_1000, 0);
    sys.periph.psm.write(8, 0x1ffff, WriteKind::Normal);
    sys.periph
        .watchdog
        .write(0x0c, 0x1234, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(4, 6, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    assert_eq!(sys.periph.watchdog.deadline(), 375);
    for _ in 0..375 {
        sys.step_one();
    }
    assert_eq!(sys.periph.watchdog.read(8, 375), 0);
    sys.step_one();
    assert_eq!(sys.current_tick.0, 376);
    assert_eq!(sys.periph.watchdog.read(8, 376), 1);
    assert_eq!(sys.periph.watchdog.read(0, 376) & (1 << 30), 0);
    assert_eq!(sys.periph.watchdog.read(0x0c, 376), 0x1234);
    assert_eq!(sys.core0.cpu.pc, 0x2000_0000);
    assert_eq!(sys.periph.timer.debug_read(sys.current_tick, 0x28), 0);
    sys.run_pin_reset();
    assert_eq!(sys.current_tick.0, 376);
    assert_eq!(sys.periph.watchdog.read(0x0c, 376), 0);
    assert_eq!(sys.periph.watchdog.read(8, 376), 0);
    assert_eq!(sys.periph.vreg.read(8), 1 << 16);
}

#[test]
fn force_and_erratum_toggle() {
    let mut sys = Rp2040System::new();
    sys.bus
        .write16(&MasterId::Cpu0, 0x2000_0000, 0xe7fe)
        .unwrap();
    sys.core0.cpu.pc = 0x2000_0000;
    sys.set_erratum_enabled(&RP2040_E1, false);
    sys.periph.watchdog.write(4, 6, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    assert_eq!(sys.periph.watchdog.deadline(), 750);
    sys.set_erratum_enabled(&RP2040_E1, true);
    assert_eq!(sys.periph.watchdog.deadline(), 375);
    sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    sys.step_one();
    assert_eq!(sys.periph.watchdog.read(8, 1), 2);
}

#[test]
fn toggling_e1_mid_count_keeps_remaining_time_value() {
    let mut sys = spin();
    sys.set_erratum_enabled(&RP2040_E1, false);
    sys.periph.watchdog.write(4, 6, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    sys.run_until(essiun_core::time::Tick(126));
    assert_eq!(sys.periph.watchdog.read(0, 126) & 0x00ff_ffff, 5);
    sys.set_erratum_enabled(&RP2040_E1, true);
    assert_eq!(sys.periph.watchdog.read(0, 126) & 0x00ff_ffff, 5);
    assert_eq!(sys.periph.watchdog.deadline(), 500);
}

#[test]
fn debugger_reset_rewinds_tick_but_keeps_erratum() {
    let mut sys = Rp2040System::new();
    sys.set_erratum_enabled(&RP2040_E1, false);
    sys.step_one();
    DebugTarget::reset(&mut sys);
    assert_eq!(sys.current_tick.0, 0);
    assert!(!sys.errata().is_enabled(&RP2040_E1));
    sys.periph.watchdog.write(4, 4, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    assert_eq!(sys.periph.watchdog.deadline(), 500);
}

#[test]
fn watchdog_boot_magic_and_fallback() {
    let mut sys = spin();
    sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    let entry = 0x2000_0201;
    sys.periph
        .watchdog
        .write(0x1c, 0xb007_c0d3, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph
        .watchdog
        .write(0x20, entry ^ 0x4ff8_3f2d, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph
        .watchdog
        .write(0x24, 0x2000_3000, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0x28, entry, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    sys.step_one();
    assert_eq!(sys.core0.cpu.pc, entry & !1);
    assert_eq!(sys.core0.cpu.sp_main, 0x2000_3000);
    assert_eq!(sys.core0.scs.nvic.read_reg(0xe000_ed08), Some(0));
    assert_eq!(sys.periph.watchdog.read(0x1c, 1), 0);

    let mut bad = spin();
    bad.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    bad.periph
        .watchdog
        .write(0x1c, 0xb007_c0d3, WriteKind::Normal, 0);
    bad.refresh_system_deadline();
    bad.periph.watchdog.write(0x20, 0, WriteKind::Normal, 0);
    bad.refresh_system_deadline();
    bad.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    bad.refresh_system_deadline();
    bad.step_one();
    assert_eq!(bad.core0.cpu.pc, 0x2000_0000);
    assert_eq!(bad.periph.watchdog.read(0x1c, 1), 0);
}

#[test]
fn fresh_watchdog_rate_follows_e1_registry() {
    let mut sys = spin();
    let dec = if sys.errata().is_enabled(&RP2040_E1) {
        2
    } else {
        1
    };
    sys.periph.watchdog.write(4, 6, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    assert_eq!(sys.periph.watchdog.deadline(), 125 * 6u64.div_ceil(dec));
}

#[test]
fn debugger_memory_writes_arm_watchdog_mmio() {
    let mut sys = spin();
    assert_eq!(
        DebugTarget::write_memory(&mut sys, 0x4005_8004, &6u32.to_le_bytes()),
        4
    );
    assert_eq!(
        DebugTarget::write_memory(&mut sys, 0x4005_8000, &(1u32 << 30).to_le_bytes()),
        4
    );
    assert_eq!(sys.periph.watchdog.deadline(), 375);
}

#[test]
fn debugger_pause_freezes_and_resume_preserves_remaining_count() {
    let mut sys = spin();
    sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    sys.periph.watchdog.write(4, 6, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    sys.run_until(essiun_core::time::Tick(126));
    DebugTarget::halt(&mut sys, 0);
    let remaining = sys.periph.watchdog.read(0, 126) & 0x00ff_ffff;
    sys.run_until(essiun_core::time::Tick(2_000));
    assert_eq!(sys.periph.watchdog.read(8, 2_000), 0);
    assert_eq!(sys.periph.watchdog.read(0, 2_000) & 0x00ff_ffff, remaining);
    assert!(DebugTarget::is_halted(&sys, 0));
    DebugTarget::resume(&mut sys, 0);
    assert_eq!(
        sys.periph.watchdog.deadline(),
        2_000 + 125 * u64::from(remaining.div_ceil(2))
    );
}

#[test]
fn watchdog_runs_when_debug_pause_bit_is_clear() {
    let mut sys = spin();
    sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    sys.periph.watchdog.write(0, 1 << 25, WriteKind::Clr, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(4, 2, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    DebugTarget::halt(&mut sys, 0);
    sys.run_until(essiun_core::time::Tick(300));
    assert_eq!(sys.periph.watchdog.read(8, sys.current_tick.0), 1);
    assert!(DebugTarget::is_halted(&sys, 0));
}

#[test]
fn core1_debug_pause_freezes_watchdog() {
    let mut sys = spin();
    sys.periph.watchdog.write(4, 2, WriteKind::Normal, 0);
    sys.refresh_system_deadline();
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    DebugTarget::halt(&mut sys, 1);
    sys.run_until(essiun_core::time::Tick(300));
    assert_eq!(sys.periph.watchdog.read(8, sys.current_tick.0), 0);
    assert_eq!(
        sys.periph.watchdog.read(0, sys.current_tick.0) & 0x00ff_ffff,
        2
    );
}

#[test]
fn watchdog_selection_is_selective() {
    let mut none = spin();
    none.periph.timer.write(none.current_tick, 0x38, 1);
    none.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    none.refresh_system_deadline();
    none.step_one();
    assert_eq!(none.periph.watchdog.read(8, 1), 2);
    assert_eq!(none.periph.timer.debug_read(none.current_tick, 0x38), 1);

    let mut core1 = spin();
    core1
        .bus
        .write16(&MasterId::Cpu0, 0x2000_0200, 0xe7fe)
        .unwrap();
    core1.launch_core1(0x2000_0200, 0x2000_4000, 0);
    core1.periph.psm.write(8, 1 << 16, WriteKind::Normal);
    core1.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    core1.refresh_system_deadline();
    core1.step_one();
    assert!(!core1.core1.is_running());
    assert_eq!(core1.core0.cpu.pc, 0x2000_0000);

    let mut periph = spin();
    periph
        .periph
        .resets
        .write(4, (1 << 21) | (1 << 22), WriteKind::Normal);
    periph.periph.timer.write(periph.current_tick, 0x38, 1);
    periph.periph.uart0.write(0x030, 0x301);
    periph.periph.uart1.write(0x030, 0x301);
    periph.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    periph.refresh_system_deadline();
    periph.step_one();
    assert_eq!(
        periph.periph.resets.read(0) & ((1 << 21) | (1 << 22)),
        (1 << 21) | (1 << 22)
    );
    assert_eq!(periph.periph.timer.debug_read(periph.current_tick, 0x38), 0);
    assert_eq!(periph.periph.uart0.read(0x030), 0);
    assert_eq!(periph.periph.uart1.read(0x030), 0x301);
}

#[test]
fn psm_resets_domain_takes_precedence_over_resets_wdsel() {
    let mut sys = spin();
    sys.periph.resets.write(4, 1 << 21, WriteKind::Normal);
    sys.periph.psm.write(8, 1 << 3, WriteKind::Normal);
    sys.periph.uart0.write(0x030, 0x301);
    sys.periph.uart1.write(0x030, 0x301);
    sys.periph.vreg.write(4, 0, WriteKind::Normal);
    let chip_reset = sys.periph.vreg.read(8);
    sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    sys.step_one();
    assert_eq!(sys.periph.resets.read(4), 0);
    assert_eq!(sys.periph.uart0.read(0x030), 0);
    assert_eq!(sys.periph.uart1.read(0x030), 0);
    assert_eq!(sys.periph.vreg.read(4), 0x91);
    assert_eq!(sys.periph.vreg.read(8), chip_reset);
}

#[test]
fn host_state_survives_run_pin_reset() {
    let mut sys = spin();
    sys.set_gpio_input(1 << 2);
    sys.update_board_gpio_input(1 << 3, 1 << 3);
    sys.set_circuit_gpio_input(1 << 4);
    sys.periph.adc.set_channel_mv(0, 1650);
    sys.periph.uart0.set_rx_baud_override(Some(115_200));
    sys.periph.uart0.write(0, b'A' as u32);
    sys.run_pin_reset();
    assert_eq!(sys.pin_levels() & 0x1c, 0x1c);
    assert_eq!(sys.periph.uart0.rx_baud_override(), Some(115_200));
    assert_eq!(sys.periph.uart0.drain_tx(), b"");
    sys.periph.adc.write(sys.current_tick, 0, 1);
    sys.periph.adc.write(sys.current_tick, 0, 1 | (1 << 2));
    for _ in 0..251 {
        sys.step_one();
    }
    assert_ne!(sys.periph.adc.debug_read(4), 0);
}

fn timed_uart_gpio_program(wait_us: u16) -> Rp2040System {
    let mut sys = Rp2040System::new();
    let code: [u16; 26] = [
        0x480c,
        0x4a0d,
        0x2301,
        0x6013,
        0x4d0c,
        0x271a,
        0x602f,
        0x4d0c,
        0x2703,
        0x602f,
        0x4d0b,
        0x2760,
        0x602f,
        0x4d0b,
        0x4f0b,
        0x602f,
        0x4a0b,
        0x4d0c,
        0x6801,
        0x2900 | wait_us,
        0xd1fc,
        0x6013,
        0x2741,
        0x602f,
        0xe7fe,
        0xbf00,
    ];
    let literals: [u32; 9] = [
        0x4005_4028,
        0xd000_0024,
        0x4003_4024,
        0x4003_4028,
        0x4003_402c,
        0x4003_4030,
        0x301,
        0xd000_001c,
        0x4003_4000,
    ];
    let mut bytes: Vec<u8> = code
        .iter()
        .flat_map(|halfword| halfword.to_le_bytes())
        .collect();
    bytes.extend(literals.iter().flat_map(|word| word.to_le_bytes()));
    sys.bus.sram_mut().load(0x2000_0000, &bytes);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.set_boot_params(0x2000_0000, 0x2000_4000, 0);
    sys.periph.psm.write(8, 0x1ffff, WriteKind::Normal);
    sys
}

fn trace_events(sys: &mut Rp2040System, steps: u64) -> Vec<(u64, &'static str)> {
    let mut events = Vec::new();
    let mut pin = sys.pin_levels() & 1;
    for _ in 0..steps {
        let tick = sys.current_tick.0;
        sys.step_one();
        let next_pin = sys.pin_levels() & 1;
        if next_pin != pin {
            events.push((tick, "gpio"));
            pin = next_pin;
        }
        for byte in sys.periph.uart0.drain_tx() {
            assert_eq!(byte, b'A');
            events.push((tick, "uart"));
        }
    }
    events
}

#[test]
fn reset_translates_firmware_timer_gpio_uart_trace() {
    let reference = trace_events(&mut timed_uart_gpio_program(0), 15_000);
    assert_eq!(
        reference
            .iter()
            .map(|(_, event)| *event)
            .collect::<Vec<_>>(),
        vec!["gpio", "uart"]
    );
    for watchdog in [false, true] {
        let mut sys = timed_uart_gpio_program(0);
        let reset_tick = 20_000;
        sys.run_until(essiun_core::time::Tick(reset_tick));
        if watchdog {
            sys.periph
                .watchdog
                .write(0, 1 << 31, WriteKind::Set, reset_tick);
            sys.refresh_system_deadline();
            sys.step_one();
        } else {
            sys.run_pin_reset();
        }
        assert_eq!(sys.periph.uart0.drain_tx(), b"A");
        let after = trace_events(&mut sys, 15_000);
        let shift = reset_tick + u64::from(watchdog);
        let shifted: Vec<_> = after
            .into_iter()
            .map(|(tick, event)| (tick - shift, event))
            .collect();
        assert_eq!(shifted, reference, "watchdog={watchdog}");
    }
}

#[test]
fn off_grid_run_pin_timer_phase_deviation_stays_below_one_us() {
    let reference = trace_events(&mut timed_uart_gpio_program(2), 15_000);
    let mut sys = timed_uart_gpio_program(2);
    let reset_tick = 20_037;
    sys.run_until(essiun_core::time::Tick(reset_tick));
    sys.run_pin_reset();
    assert_eq!(sys.periph.uart0.drain_tx(), b"A");
    let after = trace_events(&mut sys, 15_000);
    assert_eq!(after.len(), reference.len());
    for ((actual, event), (fresh, expected)) in after.into_iter().zip(reference) {
        assert_eq!(event, expected);
        assert!((actual as i64 - reset_tick as i64 - fresh as i64).abs() < 125);
    }
}
