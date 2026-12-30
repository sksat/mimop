use mimop_core::state::SaveState;
use mimop_rp2350::system::Rp2350System;

#[test]
fn variant_package_and_override_continue_after_restore() {
    use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
    use mimop_rp2350::errata::{ChipVariant, ErrataConfig, Override, RP2350_E2};
    let variant = ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn80).unwrap();
    let mut original = Rp2350System::with_errata(
        ErrataConfig::new(variant).with_override("RP2350-E2", Override::ForceOff),
    )
    .unwrap();
    original.run_until(mimop_core::time::Tick(200));
    let bytes = original.save_state().unwrap();
    let mut restored = Rp2350System::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.variant(), variant);
    assert!(!restored.errata().has(RP2350_E2));
    assert_eq!(restored.save_state().unwrap(), bytes);
    let default = Rp2350System::new();
    let readout = |system: &Rp2350System| {
        (
            system.periph.sysctrl.sysinfo.read(0),
            system.periph.sysctrl.sysinfo.read(4),
        )
    };
    assert_eq!(readout(&original), readout(&restored));
    assert_ne!(readout(&restored), readout(&default));
    original.run_until(mimop_core::time::Tick(500));
    restored.run_until(mimop_core::time::Tick(500));
    assert_eq!(
        original.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

#[test]
fn canonical_fresh_restore_and_fork() {
    let mut a = Rp2350System::new();
    a.run_until(mimop_core::time::Tick(20));
    let bytes = a.save_state().unwrap();
    eprintln!("RP2350 state bytes: {}", bytes.len());
    let mut b = Rp2350System::new();
    b.restore_state(&bytes).unwrap();
    assert_eq!(b.save_state().unwrap(), bytes);
    a.run_until(mimop_core::time::Tick(40));
    b.run_until(mimop_core::time::Tick(40));
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    assert_eq!(
        a.fork().unwrap().save_state().unwrap(),
        a.save_state().unwrap()
    );
    let mut fork = a.fork().unwrap();
    fork.bus.sram_mut().load(0x2000_1000, &[0x5a]);
    assert_eq!(a.bus.sram().as_slice()[0x1000], 0);
    assert_eq!(fork.bus.sram().as_slice()[0x1000], 0x5a);
}

#[test]
fn rp2350_pio_map_reattached() {
    use mimop_rp_common::pio::RP2350_PIO_MAP;
    use mimop_rp_common::write_kind::WriteKind;
    let a = Rp2350System::new();
    let bytes = a.save_state().unwrap();
    let mut b = Rp2350System::new();
    b.restore_state(&bytes).unwrap();
    for pio in [&mut b.periph.pio0, &mut b.periph.pio1, &mut b.periph.pio2] {
        pio.write_reg(
            RP2350_PIO_MAP.irq0_intf,
            0x01,
            WriteKind::Normal,
            mimop_core::time::Tick(0),
        );
        assert_eq!(pio.read_reg(RP2350_PIO_MAP.irq0_intf), 0x01);
    }
}

fn loop_firmware() -> Rp2350System {
    use mimop_rp2350::system::CpuCore;
    let mut sys = Rp2350System::new();
    let base = 0x2000_0100;
    sys.bus.sram_mut().load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
    if let CpuCore::Arm(cpu) = &mut sys.core0 {
        cpu.reg.set_pc(base);
        cpu.reg.set_sp_main(0x2008_0000);
    }
    sys
}

fn continue_from(make: impl Fn() -> Rp2350System, split: u64, end: u64) {
    use mimop_core::time::Tick;
    let mut a = make();
    let mut b = make();
    a.run_until(Tick(split));
    while b.current_tick.0 < split && !b.is_halted() {
        b.step_one();
    }
    assert_eq!(a.save_state().unwrap(), b.save_state().unwrap());
    let bytes = b.save_state().unwrap();
    let mut fresh = Rp2350System::new();
    fresh.restore_state(&bytes).unwrap();
    assert_eq!(fresh.save_state().unwrap(), bytes);
    if a.current_tick.0 < end && !a.is_halted() {
        a.step_one();
    }
    let mut a_gpio = Vec::new();
    let mut fresh_gpio = Vec::new();
    for chunk in 1..=64 {
        let target = split + (end - split) * chunk / 64;
        a.run_until(Tick(target));
        fresh.run_until(Tick(target));
        a_gpio.push((a.resolved_gpio.clone(), a.resolved_gpio_hi.clone()));
        fresh_gpio.push((fresh.resolved_gpio.clone(), fresh.resolved_gpio_hi.clone()));
    }
    assert_eq!(a_gpio, fresh_gpio);
    let mut a_snapshots = mimop_rp2350::snapshot::SnapshotRecorder::new();
    let mut fresh_snapshots = mimop_rp2350::snapshot::SnapshotRecorder::new();
    a_snapshots.capture(&a, "end");
    fresh_snapshots.capture(&fresh, "end");
    assert_eq!(
        format!("{:?}", a_snapshots.all()),
        format!("{:?}", fresh_snapshots.all())
    );
    assert_eq!(a.periph.uart0.drain_tx(), fresh.periph.uart0.drain_tx());
    assert_eq!(a.resolved_gpio, fresh.resolved_gpio);
    assert_eq!(a.resolved_gpio_hi, fresh.resolved_gpio_hi);
    assert_eq!(a.current_tick, fresh.current_tick);
    assert_eq!(a.is_halted(), fresh.is_halted());
    assert_eq!(a.save_state().unwrap(), fresh.save_state().unwrap());
}

#[test]
fn hand_assembled_loop_continuation() {
    for split in [0, 1, 7, 31, 90] {
        continue_from(loop_firmware, split, 120);
    }
}

#[test]
fn failed_restore_is_atomic() {
    use mimop_core::state::encode_state;
    let source = loop_firmware();
    let good = source.save_state().unwrap();
    let wrong_id = encode_state(
        mimop_core::state::StateMeta {
            id: "wrong-rp2350",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        },
        &source.to_state().unwrap(),
    )
    .unwrap();
    let wrong_schema = encode_state(
        mimop_core::state::StateMeta {
            id: "mimop-rp2350",
            variant: &[],
            schema_version: 4,
            firmware_fingerprint: None,
        },
        &source.to_state().unwrap(),
    )
    .unwrap();
    let mut corrupt = good.clone();
    corrupt[30] ^= 0x80;
    let mut target = loop_firmware();
    target.run_until(mimop_core::time::Tick(11));
    let before = target.save_state().unwrap();
    for bytes in [&wrong_id, &wrong_schema, &corrupt] {
        assert!(target.restore_state(bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
    }
}

#[test]
fn random_restore_points() {
    use proptest::prelude::*;
    let mut runner = proptest::test_runner::TestRunner::new(proptest::test_runner::Config {
        cases: 16,
        ..Default::default()
    });
    runner
        .run(
            &(0u8..4, proptest::collection::vec(1u64..80, 3)),
            |(count, points)| {
                let mut reference = loop_firmware();
                let mut split = loop_firmware();
                let mut now = 0;
                for length in points.into_iter().take(count as usize) {
                    now += length;
                    reference.run_until(mimop_core::time::Tick(now));
                    split.run_until(mimop_core::time::Tick(now));
                    let bytes = split.save_state().unwrap();
                    let mut fresh = Rp2350System::new();
                    fresh.restore_state(&bytes).unwrap();
                    split = fresh;
                }
                reference.run_until(mimop_core::time::Tick(250));
                split.run_until(mimop_core::time::Tick(250));
                prop_assert_eq!(reference.save_state().unwrap(), split.save_state().unwrap());
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn assembly_firmware_snapshots() {
    let Some(elf) =
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "dualcore_idle")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "RP2350 firmware toolchain unavailable",
        );
        return;
    };
    continue_from(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        },
        10_000,
        20_000,
    );
}

#[test]
fn sdk_firmware_snapshots() {
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "RP2350 firmware toolchain unavailable",
        );
        return;
    };
    continue_from(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&fw.hello_serial).unwrap();
            sys
        },
        80_000,
        120_000,
    );
}

#[test]
fn freertos_firmware_snapshots() {
    let Some(elf) = mimop_testkit::firmware::build_rp2350_freertos(env!("CARGO_MANIFEST_DIR"))
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "RP2350 firmware toolchain unavailable",
        );
        return;
    };
    continue_from(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        },
        150_000,
        250_000,
    );
}

#[test]
fn dormant_cores_irq_reservation_and_hstx_round_trip() {
    use mimop_core::time::Tick;
    use mimop_rp2350::system::CpuCore;
    for instruction in [0xbf20u16, 0xbf30u16] {
        // WFE / WFI
        let mut sys = loop_firmware();
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &instruction.to_le_bytes());
        sys.step_one();
        sys.launch_core1(0x2000_0100, 0x2008_0000, 0);
        sys.step_one(); // both cores have now executed WFE or WFI
        sys.nvic0.set_pending(3);
        sys.global_monitor.exclusive_read(0, 0x2000_1000, 4);
        sys.periph.hstx.push_fifo(0x1234_5678);
        let bytes = sys.save_state().unwrap();
        let mut restored = Rp2350System::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(bytes, restored.save_state().unwrap());
        assert!(matches!(restored.core1, CpuCore::Arm(_)));
        sys.run_until(Tick(20));
        restored.run_until(Tick(20));
        assert_eq!(sys.save_state().unwrap(), restored.save_state().unwrap());
    }
}

#[test]
fn peripheral_and_cpu_firmware_splits() {
    let manifest = env!("CARGO_MANIFEST_DIR");
    for name in ["uart_hi", "wfi_f3", "mpu", "fp_lazy"] {
        let Some(elf) = mimop_testkit::firmware::build_m33_asm(manifest, name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "RP2350 firmware toolchain unavailable",
            );
            return;
        };
        continue_from(
            || {
                let mut sys = Rp2350System::new();
                sys.load_elf(&elf).unwrap();
                sys
            },
            1_000,
            2_000,
        );
    }
    for name in ["dma_memcpy_loop", "pio_uart_tx", "pio_blink"] {
        let Some(elf) = mimop_testkit::firmware::build_m33_c(manifest, name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(
                "RP2350 firmware toolchain unavailable",
            );
            return;
        };
        continue_from(
            || {
                let mut sys = Rp2350System::new();
                sys.load_elf(&elf).unwrap();
                sys
            },
            10_000,
            20_000,
        );
    }
    let Some(elf) = mimop_testkit::firmware::build_m33_c_hardfp(manifest, "fp_loop") else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "RP2350 firmware toolchain unavailable",
        );
        return;
    };
    continue_from(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        },
        10_000,
        20_000,
    );
}

#[test]
fn pio2_and_hstx_run_across_restore() {
    use mimop_core::time::Tick;
    use mimop_rp_common::write_kind::WriteKind;
    continue_from(
        || {
            let mut sys = loop_firmware();
            sys.periph
                .pio2
                .write_reg(0x048, 0xe001, WriteKind::Normal, Tick(0));
            sys.periph
                .pio2
                .write_reg(0x000, 1, WriteKind::Normal, Tick(0));
            sys.periph
                .hstx
                .write_ctrl(0, 0x1005_0601, WriteKind::Normal);
            sys.periph.hstx.push_fifo(0x10); // RAW command
            sys.periph.hstx.push_fifo(0x89ab_cdef);
            sys
        },
        37,
        160,
    );
}

#[test]
fn watchdog_deadline_and_mpu_cache_rebuilt() {
    use mimop_rp_common::write_kind::WriteKind;
    let mut sys = loop_firmware();
    sys.periph
        .sysctrl
        .watchdog
        .write(4, 10, WriteKind::Normal, 0);
    sys.periph
        .sysctrl
        .watchdog
        .write(0, 1 << 30, WriteKind::Set, 0);
    sys.periph
        .sysctrl
        .watchdog
        .set_watchdog_tick_running(true, 0);
    sys.mpu0.write(0x08, 0); // RNR
    sys.mpu0.write(0x0c, 0x2004_0000); // RBAR
    sys.mpu0.write(0x10, 0x2004_1fe1); // RLAR enabled
    sys.mpu0.write(0x04, 5); // ENABLE | PRIVDEFENA
    let before = sys.periph.sysctrl.watchdog.watchdog_deadline();
    assert_eq!(before, 1500);
    let bytes = sys.save_state().unwrap();
    let mut restored = Rp2350System::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.periph.sysctrl.watchdog.watchdog_deadline(), before);
    assert_eq!(restored.save_state().unwrap(), bytes);
    sys.run_until(mimop_core::time::Tick(100));
    restored.run_until(mimop_core::time::Tick(100));
    assert_eq!(sys.save_state().unwrap(), restored.save_state().unwrap());
}

#[test]
fn uart_mid_frame_and_dma_in_flight() {
    use mimop_core::time::Tick;
    use mimop_rp_common::write_kind::WriteKind;
    let uart = || {
        let mut sys = loop_firmware();
        sys.periph.uart0.write(0x24, 1);
        sys.periph.uart0.write(0x2c, 3 << 5);
        sys.periph.uart0.write(0x30, 0x101);
        sys.periph.uart0.write(0, b'A' as u32);
        sys
    };
    let mut probe = uart();
    probe.run_until(Tick(20));
    assert!(
        probe
            .periph
            .uart0
            .next_tx_due(20)
            .is_some_and(|due| due > 20)
    );
    continue_from(uart, 20, 1000);

    let dma = || {
        let mut sys = loop_firmware();
        sys.bus.sram_mut().load(0x2000_1000, &[0x5a; 100]);
        sys.dma.write_reg(0, 0x2000_1000, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_2000, WriteKind::Normal);
        sys.dma.write_reg(8, 100, WriteKind::Normal);
        sys.dma.write_reg(
            12,
            1 | (1 << 4) | (1 << 5) | (0x3f << 17),
            WriteKind::Normal,
        );
        sys
    };
    let mut probe = dma();
    probe.run_until(Tick(10));
    let channel = probe.dma.channel_snapshot(0);
    assert!(channel.busy && channel.remaining > 0 && channel.remaining < 100);
    continue_from(dma, 10, 150);
}

#[test]
fn running_pwm_round_trip_across_batch_windows() {
    use mimop_core::time::Tick;
    for bank in 0..2 {
        let make = || {
            let mut sys = loop_firmware();
            mimop_rp2350::sysctrl::write(
                &mut sys.periph,
                0x4003_8004 + 32 * 4,
                0x56,
                mimop_rp_common::write_kind::WriteKind::Normal,
                0,
            );
            sys.periph.io_bank0.write(0x4002_8004 + 32 * 8, 4);
            let pwm = sys.periph.pwm_mut();
            let off = 8 * 0x14;
            pwm.write(off + 4, 0x23);
            pwm.write(off + 0x0c, 3);
            pwm.write(off + 0x10, 7);
            pwm.write(off, 1);
            pwm.write(if bank == 0 { 0xf8 } else { 0x104 }, 1 << 8);
            sys
        };
        let mut batched = make();
        let mut reference = make();
        let split = 83;
        batched.run_until(Tick(split));
        assert!(batched.batched_ticks() > 0);
        while reference.current_tick.0 < split {
            reference.step_one();
        }
        batched = Rp2350System::from_state(batched.to_state().unwrap()).unwrap();
        reference = Rp2350System::from_state(reference.to_state().unwrap()).unwrap();
        for target in [84, 91, 143, 299, 600] {
            batched.run_until(Tick(target));
            while reference.current_tick.0 < target {
                reference.step_one();
            }
            assert_eq!(
                batched.save_state().unwrap(),
                reference.save_state().unwrap(),
                "bank {bank} tick {target}"
            );
            assert_eq!(batched.resolved_gpio_hi, reference.resolved_gpio_hi);
        }
    }
}
