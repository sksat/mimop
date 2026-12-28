use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;
use proptest::prelude::*;

fn loop_firmware() -> Rp2040System {
    let mut sys = Rp2040System::new();
    let base = 0x2000_0100;
    // ADDS r0, #1; B to the first instruction.
    sys.bus.sram_mut().load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
    sys.core0.cpu.pc = base;
    sys
}

fn uart_firmware() -> Rp2040System {
    let mut sys = Rp2040System::new();
    let base = 0x2000_0100;
    // LDR literal UART0_DR; MOVS 'A'; STR; B back to MOVS.
    sys.bus
        .sram_mut()
        .load(base, &[0x02, 0x49, 0x41, 0x20, 0x08, 0x60, 0xfc, 0xe7]);
    sys.bus
        .sram_mut()
        .load(base + 12, &0x4003_4000u32.to_le_bytes());
    sys.core0.cpu.pc = base;
    sys
}

fn wfe_firmware() -> Rp2040System {
    let mut sys = Rp2040System::new();
    let base = 0x2000_0100;
    sys.bus.sram_mut().load(base, &[0x20, 0xbf, 0xfe, 0xe7]);
    sys.core0.cpu.pc = base;
    sys.core0.clear_event();
    sys.step_one();
    assert!(sys.core0.is_wfe_sleeping());
    sys
}

fn pending_irq_firmware() -> Rp2040System {
    let mut sys = loop_firmware();
    let vtor = 0x2000_1000;
    sys.bus
        .sram_mut()
        .load(vtor + 0x40, &0x2000_0201u32.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_0200, &[0x63, 0x25, 0x70, 0x47]);
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys.core0.scs.nvic.write_reg(0xE000_ED08, vtor);
    sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
    sys.core0.scs.nvic.set_pending(0);
    sys
}

#[test]
fn variant_and_e1_override_continue_after_restore() {
    use essiun_rp_common::errata::{Package, Rp2040Stepping, Stepping};
    use essiun_rp2040::bus::WriteKind;
    use essiun_rp2040::errata::{ChipVariant, ErrataConfig, Override, RP2040_E1};
    let variant = ChipVariant::new(Stepping::Rp2040(Rp2040Stepping::B0), Package::Qfn56).unwrap();
    let make = || {
        let mut sys = Rp2040System::with_errata(
            ErrataConfig::new(variant).with_override("RP2040-E1", Override::ForceOff),
        )
        .unwrap();
        let base = 0x2000_0100;
        sys.bus.sram_mut().load(base, &[0xfe, 0xe7]);
        sys.core0.cpu.pc = base;
        sys
    };
    let mut reference = make();
    reference.run_until(Tick(300));
    let bytes = reference.save_state().unwrap();
    let mut restored = Rp2040System::new();
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.variant(), variant);
    assert!(!restored.errata().has(RP2040_E1));
    assert_eq!(restored.save_state().unwrap(), bytes);
    let mut default = Rp2040System::new();
    assert!(default.errata().has(RP2040_E1));
    for system in [&mut reference, &mut restored, &mut default] {
        let now = system.current_tick.0;
        system.periph.watchdog.write(4, 100, WriteKind::Normal, now);
        system
            .periph
            .watchdog
            .write(0, 1 << 30, WriteKind::Normal, now);
        *system = Rp2040System::from_state(system.to_state(), None).unwrap();
        system.run_until(Tick(now + 1_000));
    }
    let count =
        |system: &Rp2040System| system.periph.watchdog.read(0, system.current_tick.0) & 0x00ff_ffff;
    assert_eq!(count(&reference), count(&restored));
    assert_ne!(count(&reference), count(&default));
    assert_state_bytes_equal(&reference, &restored);
}

#[test]
fn sram_loop_continues_after_restore() {
    let mut uninterrupted = loop_firmware();
    let mut split = loop_firmware();
    uninterrupted.run_until(Tick(100));
    split.run_until(Tick(37));
    let bytes = split.save_state().unwrap();
    let mut restored = Rp2040System::new();
    restored.restore_state(&bytes).unwrap();
    let resaved = restored.save_state().unwrap();
    assert_eq!(resaved.len(), bytes.len());
    assert_eq!(
        resaved.iter().zip(&bytes).position(|(a, b)| a != b),
        None,
        "canonical first diff"
    );
    while restored.current_tick.0 < 100 && !restored.is_halted() {
        restored.step_one();
    }
    assert_state_bytes_equal(&uninterrupted, &restored);
}

#[test]
fn debug_halt_survives_restore() {
    use essiun_core::debug::DebugTarget;
    // The watchdog's PAUSE_DBG view and the core run state follow the debug
    // halt; a restore that dropped the halt alone would resume a core whose
    // peripherals still treat it as halted.
    let mut original = loop_firmware();
    original.run_until(Tick(40));
    DebugTarget::halt(&mut original, 0);
    let bytes = original.save_state().unwrap();
    let mut restored = Rp2040System::new();
    restored.restore_state(&bytes).unwrap();
    assert!(DebugTarget::is_halted(&restored, 0));
    for sys in [&mut original, &mut restored] {
        sys.run_until(Tick(80));
        DebugTarget::resume(sys, 0);
        sys.run_until(Tick(160));
    }
    assert_state_bytes_equal(&original, &restored);
}

fn advance(sys: &mut Rp2040System, target: u64, stepped: bool) {
    if stepped {
        while sys.current_tick.0 < target && !sys.is_halted() {
            sys.step_one();
        }
    } else {
        sys.run_until(Tick(target));
    }
}

fn drain(sys: &mut Rp2040System) -> [Vec<u8>; 2] {
    [sys.periph.uart0.drain_tx(), sys.periph.uart1.drain_tx()]
}

fn assert_state_bytes_equal(a: &Rp2040System, b: &Rp2040System) {
    let left = a.save_state().unwrap();
    let right = b.save_state().unwrap();
    assert_eq!(left.len(), right.len(), "state byte length");
    assert_eq!(
        left.iter().zip(&right).position(|(x, y)| x != y),
        None,
        "first differing state byte"
    );
}

fn continuation(make: impl Fn() -> Rp2040System, split: u64, end: u64, stepped: bool) {
    let mut reference = make();
    let mut candidate = make();
    advance(&mut reference, split, !stepped);
    advance(&mut candidate, split, stepped);
    let left = reference.save_state().unwrap();
    let right = candidate.save_state().unwrap();
    assert_eq!(
        left.iter().zip(&right).position(|(a, b)| a != b),
        None,
        "pre-restore divergence at {split}"
    );
    let mut reference_output = drain(&mut reference);
    let mut candidate_output = drain(&mut candidate);
    let saved = candidate.save_state().unwrap();
    let mut restored = Rp2040System::new();
    restored.restore_state(&saved).unwrap();
    let resaved = restored.save_state().unwrap();
    assert_eq!(resaved.len(), saved.len(), "canonical length at {split}");
    assert_eq!(
        resaved.iter().zip(&saved).position(|(a, b)| a != b),
        None,
        "canonical first diff at {split}"
    );
    if restored.current_tick.0 < end && !restored.is_halted() {
        restored.step_one();
    }
    let mut reference_gpio = Vec::new();
    let mut restored_gpio = Vec::new();
    for chunk in 1..=64 {
        let target = split + (end - split) * chunk / 64;
        advance(&mut reference, target, stepped);
        advance(&mut restored, target, !stepped);
        reference_gpio.push(reference.pin_levels());
        restored_gpio.push(restored.pin_levels());
    }
    assert_eq!(reference_gpio, restored_gpio, "GPIO trace at split {split}");
    for (dst, extra) in reference_output.iter_mut().zip(drain(&mut reference)) {
        dst.extend(extra);
    }
    for (dst, extra) in candidate_output.iter_mut().zip(drain(&mut restored)) {
        dst.extend(extra);
    }
    assert_eq!(reference_output, candidate_output, "UART at split {split}");
    assert_eq!(
        reference.pin_levels(),
        restored.pin_levels(),
        "GPIO at split {split}"
    );
    assert_eq!(
        reference.is_halted(),
        restored.is_halted(),
        "halt at split {split}"
    );
    assert_eq!(
        reference.halt_reason(),
        restored.halt_reason(),
        "reason at split {split}"
    );
    assert_eq!(
        reference.current_tick, restored.current_tick,
        "tick at split {split}"
    );
    let mut reference_snapshots = essiun_rp2040::snapshot::SnapshotRecorder::new();
    let mut restored_snapshots = essiun_rp2040::snapshot::SnapshotRecorder::new();
    reference_snapshots.capture(&reference, "end");
    restored_snapshots.capture(&restored, "end");
    assert_eq!(
        format!("{:?}", reference_snapshots.all()),
        format!("{:?}", restored_snapshots.all())
    );
    let expected = reference.save_state().unwrap();
    let actual = restored.save_state().unwrap();
    assert_eq!(expected.len(), actual.len(), "length at split {split}");
    assert_eq!(
        expected.iter().zip(&actual).position(|(a, b)| a != b),
        None,
        "first differing byte at split {split}"
    );
}

#[test]
fn hand_assembled_splits_and_fork() {
    for (split, stepped) in [(1, false), (7, true), (37, false), (99, true)] {
        continuation(loop_firmware, split, 160, stepped);
    }
    let mut original = loop_firmware();
    advance(&mut original, 41, false);
    let mut fork = original.fork().unwrap();
    assert_state_bytes_equal(&original, &fork);
    advance(&mut fork, 90, true);
    assert_ne!(original.save_state().unwrap(), fork.save_state().unwrap());
    advance(&mut original, 90, false);
    assert_state_bytes_equal(&original, &fork);
    fork.bus.sram_mut().load(0x2000_1000, &[0x5a]);
    assert_eq!(original.bus.sram().as_slice()[0x1000], 0);
    assert_eq!(fork.bus.sram().as_slice()[0x1000], 0x5a);
    for (split, stepped) in [(6, true), (40, false), (90, true)] {
        continuation(uart_firmware, split, 160, stepped);
    }
    continuation(wfe_firmware, 1, 50, true);
    continuation(pending_irq_firmware, 0, 50, false);
}

#[test]
fn failed_restore_is_atomic() {
    let source = loop_firmware().save_state().unwrap();
    let mut target = Rp2040System::new();
    advance(&mut target, 11, true);
    let before = target.save_state().unwrap();
    let mut bad = source.clone();
    bad[20] ^= 1;
    let mut wrong_id = source.clone();
    wrong_id[19..32].copy_from_slice(b"xssiun-rp2040");
    let n = wrong_id.len() - 4;
    let crc = crc32fast::hash(&wrong_id[..n]);
    wrong_id[n..].copy_from_slice(&crc.to_le_bytes());
    let mut wrong_schema = source.clone();
    wrong_schema[11] ^= 1;
    let n = wrong_schema.len() - 4;
    let crc = crc32fast::hash(&wrong_schema[..n]);
    wrong_schema[n..].copy_from_slice(&crc.to_le_bytes());
    for bytes in [
        &bad[..],
        &source[..source.len() - 1],
        &wrong_id,
        &wrong_schema,
    ] {
        assert!(target.restore_state(bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn random_restore_points(mut points in prop::collection::vec(0u64..160, 0..4)) {
        points.sort_unstable();
        let mut reference = uart_firmware();
        let mut candidate = uart_firmware();
        let mut expected_output = [Vec::new(), Vec::new()];
        let mut actual_output = [Vec::new(), Vec::new()];
        for point in points {
            advance(&mut reference, point, false);
            advance(&mut candidate, point, true);
            for (dst, extra) in expected_output.iter_mut().zip(drain(&mut reference)) { dst.extend(extra); }
            for (dst, extra) in actual_output.iter_mut().zip(drain(&mut candidate)) { dst.extend(extra); }
            let bytes = candidate.save_state().unwrap();
            let mut fresh = Rp2040System::new();
            fresh.restore_state(&bytes).unwrap();
            candidate = fresh;
        }
        advance(&mut reference, 160, false);
        advance(&mut candidate, 160, true);
        for (dst, extra) in expected_output.iter_mut().zip(drain(&mut reference)) { dst.extend(extra); }
        for (dst, extra) in actual_output.iter_mut().zip(drain(&mut candidate)) { dst.extend(extra); }
        prop_assert_eq!(expected_output, actual_output);
        prop_assert_eq!(reference.save_state().unwrap(), candidate.save_state().unwrap());
    }
}

#[test]
fn firmware_continuations() {
    let fixtures = [
        ("minimal", false, 1200),
        ("dma_memcpy", true, 6000),
        ("pio_blink", true, 6000),
        ("timer_irq", false, 6000),
        ("multicore_simple", false, 6000),
        ("watchdog_reboot", true, 6000),
        ("dma_uart_tx_loop", true, 60_000),
        ("bare_blink", true, 60_000),
        ("dualcore_fifo_wait", true, 20_000),
    ];
    for (name, c, end) in fixtures {
        let elf = if c {
            essiun_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name)
        } else {
            essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
        };
        let Some(elf) = elf else {
            essiun_testkit::toolchain::require_toolchain_or_skip(
                "ARM firmware toolchain unavailable",
            );
            return;
        };
        let make = || {
            let mut sys = Rp2040System::new();
            sys.load_elf(&elf).unwrap();
            sys
        };
        if name == "dma_uart_tx_loop" {
            eprintln!(
                "saved RP2040 state size: {} bytes",
                make().save_state().unwrap().len()
            );
        }
        if name == "dma_uart_tx_loop" {
            let mut probe = make();
            let mut mid_frame = None;
            let mut mid_dma = None;
            for _ in 0..end {
                let now = probe.current_tick.0;
                if mid_frame.is_none()
                    && probe
                        .periph
                        .uart0
                        .next_tx_due(now)
                        .is_some_and(|due| due > now)
                {
                    mid_frame = Some(now);
                }
                if mid_dma.is_none() && probe.dma.has_active_channels() {
                    mid_dma = Some(now);
                }
                if mid_frame.is_some() && mid_dma.is_some() {
                    break;
                }
                if probe.step_one().is_none() {
                    break;
                }
            }
            assert!(mid_frame.is_some(), "UART never had an in-flight frame");
            assert!(mid_dma.is_some(), "DMA never became active");
            continuation(make, mid_frame.unwrap(), end, true);
            continuation(make, mid_dma.unwrap(), end, false);
        }
        for (split, stepped) in [(7, false), (129, true), (end / 2, false)] {
            continuation(make, split, end, stepped);
        }
    }
}

#[test]
fn running_pwm_round_trip_across_batch_windows() {
    for irq in [false, true] {
        let make = || {
            let mut sys = loop_firmware();
            sys.write_io_bank0(0x4001_4004, 4);
            sys.periph.pwm.write(4, 0x23);
            sys.periph.pwm.write(0x0c, 3);
            sys.periph.pwm.write(0x10, 7);
            sys.periph.pwm.write(0, 1);
            if irq {
                sys.periph.pwm.write(0xa8, 1);
            }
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
        batched = Rp2040System::from_state(batched.to_state(), None).unwrap();
        reference = Rp2040System::from_state(reference.to_state(), None).unwrap();
        for target in [84, 91, 143, 299, 600] {
            batched.run_until(Tick(target));
            while reference.current_tick.0 < target {
                reference.step_one();
            }
            assert_eq!(
                batched.save_state().unwrap(),
                reference.save_state().unwrap(),
                "IRQ {irq} tick {target}"
            );
            assert_eq!(batched.resolved_gpio, reference.resolved_gpio);
        }
    }
}

#[test]
fn fork_bytes_ignore_decode_history() {
    let base = 0x2000_0000;
    for stepped in [true, false] {
        for split in 0..=83 {
            let mut original = Rp2040System::new();
            // Only the warm cache remembers the branch line at the final store.
            original.bus.sram_mut().load(base, &[0x3e, 0xe0]);
            // STR r3,[r2]; ADDS r3,#1; CMP r3,#20; BNE loop; STR r3,[r1]; B .
            original.bus.sram_mut().load(
                base + 0x80,
                &[
                    0x13, 0x60, 0x01, 0x33, 0x14, 0x2b, 0xfb, 0xd1, 0x0b, 0x60, 0xfe, 0xe7,
                ],
            );
            original.core0.cpu.pc = base;
            original.core0.cpu.r[1] = base + 0x10;
            original.core0.cpu.r[2] = base + 0x90;
            advance(&mut original, split, stepped);
            let mut fork = original.fork().unwrap();
            let end = 82.max(split + 1);
            advance(&mut original, end, stepped);
            advance(&mut fork, end, stepped);
            assert_eq!(original.core0.cpu.pc, base + 0x8a);
            assert!(
                original.save_state().unwrap() == fork.save_state().unwrap(),
                "fork at {split}, compare at {end}, stepped={stepped}"
            );
        }
    }
}

#[test]
fn restore_after_self_modifying_store() {
    let mut original = Rp2040System::new();
    let base = 0x2000_0000;
    // Replace MOVS r0,#1; STR r2,[r1] with MOVS r0,#42; B .
    original
        .bus
        .sram_mut()
        .load(base, &[1, 0x20, 0x0a, 0x60, 0xfc, 0xe7]);
    original.core0.cpu.pc = base;
    original.core0.cpu.r[1] = base;
    original.core0.cpu.r[2] = 0xe7fe_202a;
    original.step_one();
    original.step_one();
    assert!(original.bus.is_code_dirty());
    assert!(!original.fork().unwrap().bus.is_code_dirty());
    let bytes = original.save_state().unwrap();
    let mut restored = Rp2040System::new();
    restored.restore_state(&bytes).unwrap();
    assert!(!restored.bus.is_code_dirty());
    for sys in [&mut original, &mut restored] {
        sys.run_until(Tick(10));
        assert_eq!(sys.core0.cpu.r[0], 42);
    }
    assert_state_bytes_equal(&original, &restored);
}
