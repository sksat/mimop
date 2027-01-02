//! Run-until must agree with the single-tick reference at dense boundaries.
//! These cases cover CPU-only stretches and the paths that must interrupt them.

use mimop::state::SaveState;
use mimop::time::Tick;
use mimop_rp_common::pio::block::PioBlockV1 as PioBlock;
use mimop_rp_common::write_kind::WriteKind;
use mimop_rp2350::bootrom::{BootMode, BootRom, ROM_SIZE};
use mimop_rp2350::snapshot::SnapshotRecorder;
use mimop_rp2350::system::{CpuCore, Rp2350System};
use mimop_testkit::firmware::{SdkElfs, build_pico_sdk_rp2350};
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

// RP2350 §§9.7, 9.11.3: selecting a function alone leaves ISO set.
fn enable_pad(p: &mut mimop_rp2350::system::Peripherals, pin: u32) {
    mimop_rp2350::sysctrl::write(p, 0x4003_8004 + 4 * pin, 0x56, WriteKind::Normal, 0);
}

fn route_pad(p: &mut mimop_rp2350::system::Peripherals, pin: u32, func: u32) {
    p.io_bank0.write(0x4002_8004 + 8 * pin, func);
    enable_pad(p, pin);
}

fn rom_flash_sdk(multicore: bool) -> Option<Rp2350System> {
    let path = mimop_testkit::bootrom::supplied_rp2350_rom()?;
    let fw = sdk_firmware()?;
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let stepping = match rom.version() {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => panic!("unsupported ROM version"),
    };
    let variant = mimop_rp2350::errata::REGISTRY
        .variant(stepping, "QFN60")
        .unwrap();
    let mut sys =
        Rp2350System::with_errata(mimop_rp2350::errata::ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    if multicore {
        let mc = mimop_testkit::firmware::build_pico_sdk_mc_launch(
            env!("CARGO_MANIFEST_DIR"),
            mimop_testkit::firmware::PicoSdkPlatform::Rp2350,
        )?;
        let entry = mimop_rp_common::elf::load_elf(&mut sys.bus, &mc)
            .unwrap()
            .entry_point;
        let target =
            mimop_rp2350::image_def::boot_target_in_elf(&fw.hello_serial, 4 * 1024 * 1024).unwrap();
        sys.load_elf(&fw.hello_serial).unwrap();
        let mut patched = false;
        for offset in (0..4096).step_by(4) {
            let addr = 0x1000_0000 + offset;
            if sys.bus.xip().read32(addr) == Some(target.pc | 1) {
                sys.load_flash_bytes(addr, &(entry | 1).to_le_bytes())
                    .unwrap();
                patched = true;
                break;
            }
        }
        assert!(patched);
    } else {
        sys.load_elf(&fw.hello_serial).unwrap();
    }
    Some(sys)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "real ROM equivalence runs in release")]
fn rom_flash_sdk_windows_match_step_one() {
    for multicore in [false, true] {
        let Some(mut reference) = rom_flash_sdk(multicore) else {
            return;
        };
        let Some(mut candidate) = rom_flash_sdk(multicore) else {
            return;
        };
        let mut uart = Vec::new();
        let mut checkpoints = Vec::new();
        let mut wake_ticks = Vec::new();
        let end = if multicore { 250_000 } else { 5_000_000 };
        for tick in 1..=end {
            let core1_asleep = reference.is_wfe_sleeping(1);
            assert!(
                reference.step_one(),
                "reference halted at {tick}: {:?}",
                reference.halt_reason()
            );
            if core1_asleep && !reference.is_wfe_sleeping(1) {
                wake_ticks.push(tick);
            }
            for byte in reference.periph.uart0.drain_tx() {
                uart.push((tick, byte));
            }
            if [100_000, 250_000, 1_000_000, 5_000_000].contains(&tick)
                || uart.last().is_some_and(|(t, _)| *t == tick)
                || wake_ticks.last() == Some(&tick)
            {
                checkpoints.push(tick);
            }
        }
        if multicore {
            assert!(
                !wake_ticks.is_empty(),
                "SDK FIFO launch must wake ROM core 1"
            );
        } else {
            assert!(!uart.is_empty(), "hello_serial must write UART bytes");
        }
        let Some(mut reference) = rom_flash_sdk(multicore) else {
            return;
        };
        let mut actual_uart = Vec::new();
        for tick in checkpoints {
            while reference.current_tick().0 < tick {
                assert!(reference.step_one());
            }
            reference.periph.uart0.drain_tx();
            candidate.run_until(Tick(tick));
            for byte in candidate.periph.uart0.drain_tx() {
                actual_uart.push((tick, byte));
            }
            assert_same(
                &reference,
                &candidate,
                &format!("RomFlash multicore={multicore} tick={tick}"),
            );
        }
        assert_eq!(uart, actual_uart, "UART bytes and ticks");
        let hash = |sys: &Rp2350System| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            state(sys).hash(&mut hasher);
            hasher.finish()
        };
        assert_eq!(hash(&reference), hash(&candidate), "final state hash");
        eprintln!(
            "RomFlash multicore={multicore}: batched={} windows={} fused={} dual={} asleep={} quiet={} exits={} uart={} hash={:#x}",
            candidate.batched_ticks(),
            candidate.batch_windows(),
            candidate.fused_ticks(),
            candidate.fused_dual_ticks(),
            candidate.asleep_skipped_ticks(),
            candidate.quiet_loop_entries(),
            candidate.batch_exits(),
            uart.len(),
            hash(&candidate)
        );
        assert!(
            candidate.batched_ticks() > end / 2,
            "RomFlash must batch most ticks"
        );
    }
    let Some(fw) = sdk_firmware() else { return };
    let mut direct = Rp2350System::new();
    direct.load_elf(&fw.hello_serial).unwrap();
    direct.run_until(Tick(5_000_000));
    eprintln!(
        "DirectElf: batched={} windows={} fused={} dual={} asleep={} quiet={} exits={}",
        direct.batched_ticks(),
        direct.batch_windows(),
        direct.fused_ticks(),
        direct.fused_dual_ticks(),
        direct.asleep_skipped_ticks(),
        direct.quiet_loop_entries(),
        direct.batch_exits()
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "real ROM equivalence runs in release")]
fn rom_flash_host_fifo_drain_settles_line_before_batch() {
    let Some(mut reference) = rom_flash_sdk(false) else {
        return;
    };
    let Some(mut candidate) = rom_flash_sdk(false) else {
        return;
    };
    reference.run_until(Tick(100_000));
    candidate.run_until(Tick(100_000));
    assert!(reference.periph.sio.fifo.has_rx(0));
    assert_eq!(
        reference.periph.sio.fifo.pop_back_rx(0),
        candidate.periph.sio.fifo.pop_back_rx(0)
    );
    for target in [100_001, 100_002, 100_100] {
        while reference.current_tick().0 < target {
            assert!(reference.step_one());
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, "host-drained ROM FIFO");
    }
}

static SDK_FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

fn sdk_firmware() -> Option<&'static SdkElfs> {
    SDK_FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

fn assert_apb_same(a: &Rp2350System, b: &Rp2350System) {
    for offset in [0, 4, 8, 0x10, 0x18, 0x20] {
        assert_eq!(
            a.periph.adc().debug_read(offset),
            b.periph.adc().debug_read(offset)
        );
    }
    for offset in [0, 4, 8, 0xc, 0x10, 0xf0, 0xf4, 0xf8, 0xfc, 0x100, 0x104] {
        assert_eq!(
            a.periph.pwm().debug_read(offset),
            b.periph.pwm().debug_read(offset),
            "PWM offset {offset:#x}, tick {}",
            a.current_tick().0
        );
    }
    for offset in [0, 4, 0xc, 0x10, 0x14, 0x18] {
        assert_eq!(a.periph.spi0().read(offset), b.periph.spi0().read(offset));
    }
    for offset in [0, 0x10, 0x2c, 0x30, 0x34, 0x70, 0x74] {
        assert_eq!(a.periph.i2c0().read(offset), b.periph.i2c0().read(offset));
    }
    assert_eq!(a.resolved_gpio, b.resolved_gpio);
    assert_eq!(a.resolved_gpio_hi, b.resolved_gpio_hi);
    assert_eq!(format!("{:?}", a.nvic0), format!("{:?}", b.nvic0));
    assert_eq!(format!("{:?}", a.nvic1), format!("{:?}", b.nvic1));
}

fn parked_loop() -> Rp2350System {
    park(Rp2350System::new())
}

fn rom_flash_pwm_rom(sysresetreq: bool) -> BootRom {
    let mut rom = vec![0; ROM_SIZE];
    rom[..4].copy_from_slice(&0x2008_0000u32.to_le_bytes());
    rom[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    rom[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
    for offset in (0x100..0x160).step_by(2) {
        rom[offset..offset + 2].copy_from_slice(&0xbf00u16.to_le_bytes());
    }
    if sysresetreq {
        rom[0x150..0x152].copy_from_slice(&0x6001u16.to_le_bytes());
    }
    rom[0x160..0x162].copy_from_slice(&0xe7feu16.to_le_bytes());
    rom[0x180..0x182].copy_from_slice(&0xe7feu16.to_le_bytes());
    BootRom::new(rom).unwrap()
}

fn rom_flash_pwm_window(routed: bool, sysresetreq: bool) -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.set_boot_mode(BootMode::RomFlash(rom_flash_pwm_rom(sysresetreq)))
        .unwrap();
    let CpuCore::Arm(core0) = &mut sys.core0 else {
        unreachable!()
    };
    core0.reg.r[0] = 0xe000_ed0c;
    core0.reg.r[1] = 0x05fa_0004;
    let CpuCore::Arm(core1) = &mut sys.core1 else {
        unreachable!()
    };
    core1.reg.set_pc(0x180);
    if routed {
        route_pad(&mut sys.periph, 0, 4);
    }
    let pwm = sys.periph.pwm_mut();
    pwm.write(0x04, 4 << 4);
    pwm.write(0x0c, 3);
    pwm.write(0x10, 7);
    pwm.write(0, 1);
    sys
}

#[test]
fn rom_flash_pwm_windows_and_sysresetreq_match_step_one() {
    for routed in [false, true] {
        for sysresetreq in [false, true] {
            let make = || rom_flash_pwm_window(routed, sysresetreq);
            check(make, 90);
            let mut probe = make();
            probe.run_until(Tick(120));
            assert!(probe.batched_ticks() > 0);
            if sysresetreq {
                assert!(probe.batch_exits() > 0);
            }
            assert!(!probe.periph.pwm().is_lazy());
        }
    }
}

#[test]
fn rom_flash_running_pwm_round_trips_across_windows() {
    for routed in [false, true] {
        let mut reference = rom_flash_pwm_window(routed, false);
        let mut candidate = rom_flash_pwm_window(routed, false);
        candidate.run_until(Tick(43));
        while reference.current_tick().0 < 43 {
            reference.step_one();
        }
        let candidate_bytes = candidate.save_state().unwrap();
        let reference_bytes = reference.save_state().unwrap();
        candidate = rom_flash_pwm_window(routed, false);
        reference = rom_flash_pwm_window(routed, false);
        candidate.restore_state(&candidate_bytes).unwrap();
        reference.restore_state(&reference_bytes).unwrap();
        assert_eq!(candidate.save_state().unwrap(), candidate_bytes);
        assert_eq!(reference.save_state().unwrap(), reference_bytes);
        for target in [44, 55, 77, 103] {
            candidate.run_until(Tick(target));
            while reference.current_tick().0 < target {
                reference.step_one();
            }
            assert_same(&reference, &candidate, "RomFlash PWM after restore");
        }
    }
}

#[test]
fn pwm_routed_edges_batch_and_match_each_tick() {
    for phase_correct in [false, true] {
        for inverted_a in [false, true] {
            let make = || {
                let mut sys = parked_loop();
                route_pad(&mut sys.periph, 0, 4);
                route_pad(&mut sys.periph, 1, 4);
                let pwm = sys.periph.pwm_mut();
                pwm.write(0x04, 2 << 4);
                pwm.write(0x0c, 3 | (5 << 16));
                pwm.write(0x10, 7);
                pwm.write(
                    0,
                    1 | ((phase_correct as u32) << 1) | ((inverted_a as u32) << 2),
                );
                sys
            };
            compare_every_tick_n(make, 100);
            let mut probe = make();
            probe.run_until(Tick(2000));
            assert!(
                probe.batched_ticks() > 500,
                "PWM edges should leave quiet ticks batched"
            );
            assert!(!probe.periph.pwm().is_lazy());
            let (mut reference, mut candidate) = (make(), make());
            for _ in 0..2000 {
                reference.step_one();
            }
            candidate.run_until(Tick(2000));
            assert_same(&reference, &candidate, "PWM routed edges");
        }
    }
}

#[test]
fn pwm_dual_core_quiet_window_counts_resolves() {
    let make = || {
        dual(&COUNTER, &COUNTER, |sys| {
            let pwm = sys.periph.pwm_mut();
            pwm.write(0x04, 4 << 4);
            pwm.write(0x10, 0xffff);
            pwm.write(0, 1);
        })
    };
    check(make, 64);
    let mut probe = make();
    probe.run_until(Tick(1000));
    assert!(probe.fused_dual_ticks() > 500);
}

fn pwm_pio_overlap(routed: bool, dual_core: bool) -> Rp2350System {
    let mut sys = if dual_core {
        dual(&COUNTER, &COUNTER, |_| {})
    } else {
        parked_loop()
    };
    route_pad(&mut sys.periph, 25, 6);
    if routed {
        route_pad(&mut sys.periph, 2, 4);
    }
    arm_pio(
        &mut sys.periph.pio0,
        &[0xe081, 0xe301, 0xe300],
        3,
        25,
        Tick(0),
    );
    let pwm = sys.periph.pwm_mut();
    pwm.write(0x04, 4 << 4);
    pwm.write(0x10, 0xffff);
    pwm.write(0, 1);
    sys
}

#[test]
fn pwm_pio_overlapping_resolves_match_each_tick() {
    for routed in [false, true] {
        let make = || pwm_pio_overlap(routed, false);
        compare_every_tick_n(make, 100);
        let mut probe = make();
        probe.run_until(Tick(1000));
        assert!(probe.batched_ticks() > 500, "routed {routed}");
    }
}

#[test]
fn pwm_pio_unrouted_poll_fast_forward_counts_resolves() {
    let make = || {
        let mut sys = poll_case(&POLL_SPIN, |sys| {
            route_pad(&mut sys.periph, 25, 6);
            arm_pio(
                &mut sys.periph.pio0,
                &[0xe081, 0xe301, 0xe300],
                3,
                25,
                Tick(0),
            );
            poll_regs(sys, PIO1_BASE, 0, 1);
        });
        let pwm = sys.periph.pwm_mut();
        pwm.write(0x04, 4 << 4);
        pwm.write(0x10, 0xffff);
        pwm.write(0, 1);
        sys
    };
    compare_every_tick_n(make, 100);
    let mut probe = make();
    probe.run_until(Tick(20_000));
    assert!(probe.poll_ff_ticks() > 0);
}

#[test]
fn pwm_pio_dual_core_overlapping_resolves_match_each_tick() {
    let make = || pwm_pio_overlap(true, true);
    check(make, 100);
    let mut probe = make();
    probe.run_until(Tick(1000));
    assert!(probe.fused_dual_ticks() > 500);
}

#[test]
fn pwm_unrouted_long_window_batches() {
    let make = || {
        let mut sys = parked_loop();
        let pwm = sys.periph.pwm_mut();
        pwm.write(0x04, 4 << 4);
        pwm.write(0x10, 0xffff);
        pwm.write(0, 1);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(100_000));
    assert!(probe.batched_ticks() >= 99_000);
    assert!(!probe.periph.pwm().is_lazy());
    let (mut reference, mut candidate) = (make(), make());
    for _ in 0..100_000 {
        reference.step_one();
    }
    candidate.run_until(Tick(100_000));
    assert_same(&reference, &candidate, "PWM unrouted");
}

#[test]
fn pwm_cpu_register_access_flushes_quiet_ticks() {
    for (offset, instruction, value) in [
        (0x08, 0x6801, 0),    // CTR read
        (0xf4, 0x6801, 0),    // INTR read
        (0x0c, 0x6001, 9),    // CC write
        (0x200c, 0x6001, 8),  // CC SET alias
        (0x10, 0x8001, 11),   // TOP halfword write
        (0x04, 0x7001, 0x20), // DIV byte write
        (0x08, 0x6001, 5),    // CTR write
        (0x00, 0x6001, 0x81), // PH_ADV
        (0x00, 0x6001, 0x41), // PH_RET
        (0xf0, 0x6001, 0),    // global EN
    ] {
        let make = || {
            let mut sys = parked_loop();
            let pwm = sys.periph.pwm_mut();
            pwm.write(0x04, 4 << 4);
            pwm.write(0x10, 0xffff);
            pwm.write(0, 1);
            let mut code = vec![0xbf00; 40];
            code.extend([0x2100 | value as u16, instruction, 0xe7fe]);
            load(&code, 0x2000_0000, &mut sys);
            cpu(&mut sys, 0).reg.r[0] = 0x400a_8000 + offset;
            sys
        };
        compare_every_tick_n(make, 64);
        let mut probe = make();
        probe.run_until(Tick(100));
        assert!(probe.batched_ticks() > 30, "offset {offset:#x}");
        assert!(!probe.periph.pwm().is_lazy());
    }
}

#[test]
fn pwm_b_pin_divmode_refuses_batch() {
    let make = || {
        let mut sys = parked_loop();
        let pwm = sys.periph.pwm_mut();
        pwm.write(0x10, 7);
        pwm.write(0, 1 | (1 << 4));
        sys
    };
    compare_every_tick_n(make, 64);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert_eq!(probe.batched_ticks(), 0);
}

#[test]
fn pwm_dma_cc_write_escapes_and_matches() {
    let make = || {
        let mut sys = dma_case(0x2000_0100, 0x400a_800c, 1, 2, 0x3f);
        let pwm = sys.periph.pwm_mut();
        pwm.write(0x04, 4 << 4);
        pwm.write(0x10, 0xffff);
        pwm.write(0, 1);
        sys
    };
    compare_every_tick_n(make, 10);
    let mut probe = make();
    probe.run_until(Tick(20));
    assert!(probe.batch_exits() > 0);
    assert!(!probe.periph.pwm().is_lazy());
}

#[test]
fn pio_waits_on_pwm_pad_while_cpu_batches() {
    let make = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 0, 4);
        let pwm = sys.periph.pwm_mut();
        pwm.write(0x04, 2 << 4);
        pwm.write(0x0c, 3);
        pwm.write(0x10, 7);
        pwm.write(0, 1);
        arm_pio(&mut sys.periph.pio0, &[0x20a0, 0x2020], 1, 0, Tick(0));
        sys.step_one();
        sys
    };
    let (mut reference, mut candidate) = (make(), make());
    let start = reference.current_tick().0;
    for tick in start + 1..=start + 100 {
        reference.step_one();
        candidate.run_until(Tick(tick));
        assert_same(&reference, &candidate, &format!("PWM PIO tick {tick}"));
    }
    let mut probe = make();
    probe.run_until(Tick(1000));
    assert!(probe.batched_ticks() > 500);
    assert!(!probe.periph.pwm().is_lazy());
}

#[test]
fn pwm_wrap_deadline_enters_hand_assembled_handlers() {
    for bank in 0..2 {
        let make = || {
            let mut sys = parked_loop();
            let vtor = 0x2000_1000;
            let handler = 0x2000_0200;
            sys.bus
                .sram_mut()
                .load(vtor + 4 * (16 + 8 + bank), &(handler | 1u32).to_le_bytes());
            load(
                &[
                    0x4803, 0x2105, 0x6001, 0x4803, 0x2101, 0x6001, 0x4770, 0xbf00,
                ],
                handler,
                &mut sys,
            );
            sys.bus
                .sram_mut()
                .load(handler + 16, &0x400a_800cu32.to_le_bytes());
            // The handler acknowledges INTR so later wraps end later windows too.
            sys.bus
                .sram_mut()
                .load(handler + 20, &0x400a_80f4u32.to_le_bytes());
            sys.scs0.write(0xD08, vtor);
            sys.nvic0.write_reg(0x100, 1 << (8 + bank));
            route_pad(&mut sys.periph, 0, 4);
            let pwm = sys.periph.pwm_mut();
            pwm.write(4, 0x20);
            pwm.write(0x0c, 1);
            pwm.write(0x10, 7);
            pwm.write(if bank == 0 { 0xf8 } else { 0x104 }, 1);
            pwm.write(0, 1);
            sys
        };
        let mut reference = make();
        for target in [14, 15, 16, 17, 24, 40, 80, 81, 200, 600] {
            while reference.current_tick().0 < target {
                reference.step_one();
            }
            let mut candidate = make();
            candidate.run_until(Tick(target));
            assert_same(
                &reference,
                &candidate,
                &format!("PWM deadline bank {bank} tick {target}"),
            );
            assert!(candidate.batched_ticks() > 0);
            if target == 80 {
                assert_eq!(candidate.periph.pwm().read(0x0c), 5);
            }
            if target == 600 {
                assert!(
                    candidate.batched_ticks() > 200,
                    "batched {}",
                    candidate.batched_ticks()
                );
            }
        }
    }
}

#[test]
fn pwm_wrap_handler_rewrites_cc_from_both_irq_banks() {
    let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "pwm_fade")
    else {
        return;
    };
    for bank in 0..2 {
        let make = || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            for _ in 0..1000 {
                sys.step_one();
            }
            assert!(sys.periph.pwm().slice_enabled(4));
            sys.periph.pwm_mut().write(4 * 0x14 + 0x10, 31);
            // Let the old period wrap and latch the buffered TOP.
            sys.periph.pwm_mut().write(4 * 0x14 + 0x08, 0xfffe);
            if bank == 1 {
                sys.periph.pwm_mut().write(0xf8, 0);
                sys.periph.pwm_mut().write(0x104, 1 << 4);
                sys.nvic0.write_reg(0x100, 1 << 9);
            }
            sys
        };
        let mut reference = make();
        let start = reference.current_tick().0;
        for delta in [5, 17, 100, 333, 1000, 5000] {
            let target = start + delta;
            while reference.current_tick().0 < target {
                reference.step_one();
            }
            let mut candidate = make();
            candidate.run_until(Tick(target));
            assert_same(
                &reference,
                &candidate,
                &format!("PWM IRQ bank {bank} tick {target}"),
            );
            if delta == 5000 {
                assert!(candidate.batched_ticks() > 0);
                assert_ne!(candidate.periph.pwm().read(4 * 0x14 + 0x0c), 0);
            }
        }
    }
}

/// The A4 default with both DMA errata forced off, so the erratum-free branches
/// of the settle path are compared against `step_one` too.
fn parked_loop_dma_errata_off() -> Rp2350System {
    let config = mimop_rp2350::errata::ErrataConfig::new(mimop_rp2350::errata::REGISTRY.default)
        .with_override("RP2350-E5", mimop_rp2350::errata::Override::ForceOff)
        .with_override("RP2350-E8", mimop_rp2350::errata::Override::ForceOff);
    park(Rp2350System::with_errata(config).unwrap())
}

fn park(mut sys: Rp2350System) -> Rp2350System {
    let pc = 0x2000_0000;
    sys.bus.sram_mut().load(pc, &0xE7FEu16.to_le_bytes());
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.set_pc(pc);
    state.reg.set_sp_main(0x2008_0000);
    sys
}

#[test]
fn spi_dma_loopback_matches_each_tick() {
    let Some(elf) =
        mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "spi_dma_loopback")
    else {
        return;
    };
    compare_every_tick_n(
        || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        },
        400,
    );
}

#[test]
fn free_running_adc_dma_matches_each_tick() {
    compare_every_tick_n(
        || {
            let mut sys = parked_loop();
            for channel in 0..3 {
                sys.periph
                    .set_adc_channel_mv(channel, (channel as u32 + 1) * 700);
            }
            sys.periph.adc_mut().write(Tick(0), 0x10, 500 << 8);
            sys.periph
                .adc_mut()
                .write(Tick(0), 8, 1 | (1 << 3) | (1 << 24));
            sys.periph
                .adc_mut()
                .write(Tick(0), 0, 1 | (1 << 3) | (0b111 << 16));
            for (offset, value) in [
                (0, 0x400a_000c),
                (4, 0x2000_1000),
                (8, 8),
                (12, 1 | (2 << 2) | (1 << 6) | (48 << 17)),
            ] {
                sys.dma.write_reg(offset, value, WriteKind::Normal);
            }
            sys
        },
        1500,
    );
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "multi-million-tick SDK equivalence runs in release"
)]
fn sdk_pwm_adc_examples_match_step_one() {
    let Some(fw) = sdk_firmware() else { return };
    for elf in [&fw.pwm_led_fade, &fw.hello_adc, &fw.onboard_temperature] {
        let mut reference = Rp2350System::new();
        let mut candidate = Rp2350System::new();
        reference.load_elf(elf).unwrap();
        candidate.load_elf(elf).unwrap();
        for target in [100_000, 500_000, 1_000_000, 2_500_000] {
            while reference.current_tick().0 < target && !reference.is_halted() {
                reference.step_one();
            }
            candidate.run_until(Tick(target));
            assert_same(&reference, &candidate, &format!("SDK checkpoint {target}"));
            if std::ptr::eq(elf, &fw.hello_adc) && target == 500_000 {
                reference.periph.set_adc_channel_mv(0, 3300);
                candidate.periph.set_adc_channel_mv(0, 3300);
            }
        }
    }
}

#[test]
fn dma_fabric_and_control_blocks_match_step_one() {
    for dest in [
        0x5000_0078,
        0x5000_2040,
        0x5020_2048,
        0xd000_0000,
        0xe000_e010,
    ] {
        let make = || {
            let mut sys = parked_loop();
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &[1, 0, 0, 0, 0, 1, 0, 32]);
            let ctrl = 9 | (63 << 17);
            for (off, value) in [
                (0x44, 0x2000_0200),
                (0x50, ctrl | (1 << 13)),
                (0, 0x2000_0100),
                (4, dest),
                (8, 2),
                (12, ctrl | 16 | (1 << 6)),
            ] {
                sys.dma.write_reg(off, value, WriteKind::Normal);
            }
            sys
        };
        compare_every_tick_n(make, 8);
    }
}

#[test]
fn dma_chain_zero_and_abort_match_step_one() {
    for off in [false, true] {
        for case in 0..3 {
            let make = || {
                let mut sys = if off {
                    parked_loop_dma_errata_off()
                } else {
                    parked_loop()
                };
                sys.bus
                    .sram_mut()
                    .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
                sys.bus
                    .sram_mut()
                    .load(0x2000_0110, &0x8765_4321u32.to_le_bytes());
                let ctrl = 1 | (2 << 2) | (0x3f << 17);
                sys.dma.write_reg(0x40, 0x2000_0110, WriteKind::Normal);
                sys.dma.write_reg(0x44, 0x2000_0210, WriteKind::Normal);
                sys.dma.write_reg(0x48, 1, WriteKind::Normal);
                sys.dma.write_reg(0x50, ctrl | (1 << 13), WriteKind::Normal);
                sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
                sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
                sys.dma
                    .write_reg(8, if case == 1 { 0 } else { 1 }, WriteKind::Normal);
                sys.dma.write_reg(12, ctrl | (1 << 13), WriteKind::Normal);
                if case == 2 {
                    sys.dma.write_reg(0x464, 1, WriteKind::Normal);
                }
                sys
            };
            dma_windows(make, &[16, 64]);
            let (mut reference, mut candidate) = (make(), make());
            for target in [1, 2, 3, 4, 5, 8, 16] {
                while reference.current_tick().0 < target {
                    reference.step_one();
                }
                candidate.run_until(Tick(target));
                assert_same(
                    &reference,
                    &candidate,
                    &format!("E5/E8 off={off} case {case} tick {target}"),
                );
            }
            let mut probe = make();
            probe.run_until(Tick(8));
            if case == 2 {
                assert_eq!(probe.bus.sram().read32(0x2000_0200), Some(0));
                assert_eq!(probe.dma.read_reg(0x464), 0);
            } else if case == 1 {
                assert_eq!(
                    probe.bus.sram().read32(0x2000_0210),
                    if off { Some(0x8765_4321) } else { Some(0) }
                );
                assert_eq!(probe.dma.last_writer(), if off { Some(1) } else { None });
            } else {
                assert_eq!(probe.bus.sram().read32(0x2000_0210), Some(0x8765_4321));
                assert_eq!(probe.dma.last_writer(), Some(1));
            }
        }
    }
}

#[test]
fn dma_e5_retrigger_completion_matches_step_one() {
    for off in [false, true] {
        let make = || {
            let mut sys = if off {
                parked_loop_dma_errata_off()
            } else {
                parked_loop()
            };
            let ctrl_a = 1 | (2 << 2) | (1 << 13) | (0x3f << 17);
            let ctrl_b = 1 | (2 << 2) | (0x3f << 17);
            sys.bus.sram_mut().load(0x2000_0100, &42u32.to_le_bytes());
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma.write_reg(8, 2, WriteKind::Normal);
            sys.dma.write_reg(0x50, ctrl_b, WriteKind::Normal);
            sys.dma.write_reg(0x48, 1, WriteKind::Normal);
            sys.dma.write_reg(12, ctrl_a, WriteKind::Normal);
            sys.step_one();
            sys.dma.write_reg(0x464, 1, WriteKind::Normal);
            sys.step_one();
            sys.dma.write_reg(0x1c, 1, WriteKind::Normal);
            sys
        };
        let (mut reference, mut candidate) = (make(), make());
        dma_windows(make, &[9, 64]);
        for target in 3..=8 {
            while reference.current_tick().0 < target {
                reference.step_one();
            }
            candidate.run_until(Tick(target));
            assert_same(
                &reference,
                &candidate,
                &format!("E5 off={off} tick {target}"),
            );
        }
    }
}

fn compare(mut reference: Rp2350System, mut candidate: Rp2350System) {
    for target in [
        1, 2, 3, 7, 31, 64, 65, 127, 128, 255, 512, 1024, 3000, 6000, 10_000, 15_000,
    ] {
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        let mut a = SnapshotRecorder::new();
        let mut b = SnapshotRecorder::new();
        let probes = [0x2000_0000, 0x2000_0100, 0x2000_0200];
        a.capture_with_probes(&reference, "state", &probes);
        b.capture_with_probes(&candidate, "state", &probes);
        assert_eq!(
            format!("{:?}", a.all()),
            format!("{:?}", b.all()),
            "tick {target}"
        );
        assert_eq!(
            format!("{:?}", reference.resolved_gpio_hi),
            format!("{:?}", candidate.resolved_gpio_hi)
        );
        assert_apb_same(&reference, &candidate);
        for (left, right) in [
            (&reference.periph.pio0, &candidate.periph.pio0),
            (&reference.periph.pio1, &candidate.periph.pio1),
            (&reference.periph.pio2, &candidate.periph.pio2),
        ] {
            assert_eq!(
                (left.next_due(), left.fdebug, left.irq_flags),
                (right.next_due(), right.fdebug, right.irq_flags),
                "tick {target}"
            );
            assert_eq!(
                format!("{:?}", left.sm),
                format!("{:?}", right.sm),
                "tick {target}"
            );
            assert_eq!(
                format!("{:?}", left.fifo),
                format!("{:?}", right.fifo),
                "tick {target}"
            );
            assert_eq!(left.last_gpio_in(), right.last_gpio_in(), "tick {target}");
        }
        for i in 0..2 {
            assert_eq!(
                reference.nvic0.pending_word(i),
                candidate.nvic0.pending_word(i)
            );
            assert_eq!(
                reference.nvic1.pending_word(i),
                candidate.nvic1.pending_word(i)
            );
        }
        assert_eq!(
            reference.periph.timer0.read(reference.current_tick(), 0x48),
            candidate.periph.timer0.read(candidate.current_tick(), 0x48)
        );
        for (left, right) in [
            (
                format!("{:?}", reference.periph.sio),
                format!("{:?}", candidate.periph.sio),
            ),
            (
                format!("{:?}", reference.periph.uart0),
                format!("{:?}", candidate.periph.uart0),
            ),
            (
                format!("{:?}", reference.periph.uart1),
                format!("{:?}", candidate.periph.uart1),
            ),
            (
                format!("{:?}", reference.periph.timer0),
                format!("{:?}", candidate.periph.timer0),
            ),
            (
                format!("{:?}", reference.periph.timer1),
                format!("{:?}", candidate.periph.timer1),
            ),
            (
                format!("{:?}", reference.scs0),
                format!("{:?}", candidate.scs0),
            ),
            (
                format!("{:?}", reference.nvic0),
                format!("{:?}", candidate.nvic0),
            ),
            (
                format!("{:?}", reference.mpu0),
                format!("{:?}", candidate.mpu0),
            ),
        ] {
            assert_eq!(left, right, "tick {target}");
        }
        let sram = reference.bus.sram();
        let other_sram = candidate.bus.sram();
        for offset in (0..sram.size()).step_by(4) {
            let addr = sram.base() + offset as u32;
            assert_eq!(
                sram.read32(addr),
                other_sram.read32(addr),
                "tick {target}, addr {addr:#x}"
            );
        }
    }
}

#[test]
fn host_input_change_between_windows_matches_step_one() {
    let mut reference = parked_loop();
    let mut candidate = parked_loop();
    for sys in [&mut reference, &mut candidate] {
        enable_pad(&mut sys.periph, 3);
        sys.periph.pio0.instr_mem[0] = 0x20a0;
        sys.periph.pio0.instr_mem[1] = 0x4001;
        sys.periph.pio0.instr_mem[2] = 0x0002;
        sys.periph.pio0.sm_config[0].in_base = 3;
        sys.periph.pio0.set_ctrl(1, Tick::ZERO);
    }
    candidate.run_until(Tick(200));
    while reference.current_tick().0 < 200 {
        reference.step_one();
    }
    reference.set_external_gpio_input(1 << 3);
    candidate.set_external_gpio_input(1 << 3);
    candidate.run_until(Tick(400));
    while reference.current_tick().0 < 400 {
        reference.step_one();
    }
    assert_eq!(
        candidate.resolved_gpio.input(),
        reference.resolved_gpio.input()
    );
    assert_eq!(
        candidate.periph.pio0.last_gpio_in(),
        reference.periph.pio0.last_gpio_in()
    );
    assert_ne!(candidate.periph.pio0.sm[0].isr, 0);
    assert_eq!(
        candidate.periph.pio0.sm[0].pc,
        reference.periph.pio0.sm[0].pc
    );
    assert_eq!(
        candidate.periph.pio0.sm[0].isr,
        reference.periph.pio0.sm[0].isr
    );
    assert_eq!(
        candidate.periph.sio.gpio.input(),
        reference.periph.sio.gpio.input()
    );
}

/// Recreate the optimized system at every tick so each `run_until` call can
/// actually batch. Compare its state with a continuously stepped reference.
fn compare_every_tick(make: impl Fn() -> Rp2350System) {
    compare_every_tick_n(make, 256);
}

fn compare_every_tick_n(make: impl Fn() -> Rp2350System, ticks: u64) {
    compare_ticks(make, ticks, false);
}

fn compare_ticks(make: impl Fn() -> Rp2350System, ticks: u64, full_state: bool) {
    let mut reference = make();
    for tick in 1..=ticks {
        reference.step_one();
        let mut candidate = make();
        candidate.run_until(Tick(tick));
        let mut a = SnapshotRecorder::new();
        let mut b = SnapshotRecorder::new();
        a.capture_with_probes(&reference, "state", &[0x2000_0100, 0x2000_0200]);
        b.capture_with_probes(&candidate, "state", &[0x2000_0100, 0x2000_0200]);
        assert_eq!(
            format!("{:?}", a.all()),
            format!("{:?}", b.all()),
            "tick {tick}"
        );
        assert_eq!(
            format!("{:?}", reference.resolved_gpio_hi),
            format!("{:?}", candidate.resolved_gpio_hi)
        );
        if full_state {
            assert_same(&reference, &candidate, &format!("tick {tick}"));
        } else {
            assert_apb_same(&reference, &candidate);
            #[cfg(feature = "profile")]
            assert_profile_same(&reference, &candidate, &format!("tick {tick}"));
        }
        for (left, right) in [
            (&reference.periph.pio0, &candidate.periph.pio0),
            (&reference.periph.pio1, &candidate.periph.pio1),
            (&reference.periph.pio2, &candidate.periph.pio2),
        ] {
            assert_eq!(
                (left.next_due(), left.fdebug, left.irq_flags),
                (right.next_due(), right.fdebug, right.irq_flags),
                "tick {tick}"
            );
            assert_eq!(
                format!("{:?}", left.sm),
                format!("{:?}", right.sm),
                "tick {tick}"
            );
            assert_eq!(
                format!("{:?}", left.fifo),
                format!("{:?}", right.fifo),
                "tick {tick}"
            );
            assert_eq!(left.last_gpio_in(), right.last_gpio_in(), "tick {tick}");
        }
        assert_eq!(
            format!("{:?}", reference.scs0),
            format!("{:?}", candidate.scs0)
        );
        assert_eq!(
            format!("{:?}", reference.periph.timer0),
            format!("{:?}", candidate.periph.timer0)
        );
    }
}

#[test]
fn fused_alu_it_and_branch_loop() {
    fn make() -> Rp2350System {
        let mut sys = parked_loop();
        // movs r0,#0; adds r0,#1; cmp r0,#1; it ne; movne r1,#7;
        // bl subroutine; b loop; subroutine: bx lr.
        let code = [
            0x2000u16, 0x3001, 0x2801, 0xbf18, 0x2107, 0xf000, 0xf801, 0xe7f9, 0x4770,
        ];
        let bytes: Vec<_> = code.into_iter().flat_map(u16::to_le_bytes).collect();
        sys.bus.sram_mut().load(0x2000_0000, &bytes);
        sys
    }
    compare_every_tick(make);
    let mut sys = make();
    sys.run_until(Tick(256));
    assert!(sys.fused_ticks() > 100);
}

#[test]
fn fused_cache_aliases_and_same_encoding() {
    fn make() -> Rp2350System {
        let mut sys = parked_loop();
        // b.w to each other's slot in the decode cache.
        const { assert!(2 * mimop_rp2350::cpu::decode_cache::ENTRIES == 0x8000) };
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &0xf007u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0002, &0xbffeu16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_8000, &0xf7f7u16.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_8002, &0xbffeu16.to_le_bytes());
        sys
    }
    compare_every_tick(make);
    let mut sys = make();
    sys.run_until(Tick(256));
    assert!(sys.fused_ticks() > 100);
    let mut stepped = make();
    stepped.step_one();
    assert_eq!(cpu(&mut stepped, 0).pc(), 0x2000_8000);
    stepped.step_one();
    assert_eq!(cpu(&mut stepped, 0).pc(), 0x2000_0000);
}

#[test]
fn fused_same_encoding_at_two_pcs() {
    let make = || single(&[0xbf00, 0xe001, 0xbf00, 0xbf00, 0xbf00, 0xe7f9], |_| {});
    check(make, 32);
    let mut sys = make();
    sys.run_until(Tick(256));
    assert!(sys.fused_ticks() > 200);
}

#[test]
fn cpu_only_and_mmio_firmware() {
    compare(parked_loop(), parked_loop());
    compare_every_tick(parked_loop);
    for name in ["blink_sio", "blink_sio_mpu", "gpioc_ops", "fault_f3"] {
        let Some(elf) = (if name == "gpioc_ops" {
            mimop_testkit::firmware::build_pico_sdk_rp2350_firmware(
                env!("CARGO_MANIFEST_DIR"),
                name,
            )
        } else {
            mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)
        }) else {
            continue;
        };
        let mut a = Rp2350System::new();
        let mut b = Rp2350System::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "blink_sio_mpu" {
            let mut probe = Rp2350System::new();
            probe.load_elf(&elf).unwrap();
            probe.run_until(Tick(2000));
            assert!(probe.mpu0.enabled());
            assert!(probe.fused_ticks() > 1800);
        }
        compare(a, b);
        compare_every_tick(|| {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        });
    }
}

#[test]
fn irq_firmware_and_active_dma_pio() {
    if let Some(elf) = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "wfi_f3")
    {
        let mut a = Rp2350System::new();
        let mut b = Rp2350System::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        compare(a, b);
        compare_every_tick(|| {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        });
    }
    compare(active_dma_pio(), active_dma_pio());
    compare_every_tick(active_dma_pio);
}

fn active_dma_pio() -> Rp2350System {
    let mut sys = parked_loop();
    sys.bus.sram_mut().load(0x2000_0100, &42u32.to_le_bytes());
    sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
    sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
    sys.dma.write_reg(8, 1, WriteKind::Normal);
    sys.dma.write_reg(12, 1 | (0x3f << 17), WriteKind::Normal);
    sys.periph.pio0.instr_mem[0] = 0;
    sys.periph.pio0.set_ctrl(1, Tick(0));
    sys
}

#[test]
fn dma_unpaced_memory_transfer_fuses() {
    let make = || {
        let mut sys = parked_loop();
        for i in 0..512u32 {
            sys.bus
                .sram_mut()
                .load(0x2000_1000 + i * 4, &i.to_le_bytes());
        }
        sys.dma.write_reg(0, 0x2000_1000, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_2000, WriteKind::Normal);
        sys.dma.write_reg(8, 512, WriteKind::Normal);
        sys.dma.write_reg(
            12,
            1 | (0x3f << 17) | (1 << 4) | (1 << 6),
            WriteKind::Normal,
        );
        sys
    };
    check(make, 96);
    let mut probe = make();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 100);
}

#[test]
fn dma_ws2812_firmware_fuses() {
    let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "dma_ws2812")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("dma_ws2812: toolchain unavailable");
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys
    };
    let (mut reference, mut candidate) = (make(), make());
    for target in [40_000, 100_000] {
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("dma_ws2812 tick {target}"));
    }
    assert!(candidate.fused_ticks() > 10_000);
}

fn dma_case(src: u32, dst: u32, count: u32, size: u32, treq: u32) -> Rp2350System {
    let mut sys = parked_loop();
    sys.bus
        .sram_mut()
        .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
    sys.dma.write_reg(0, src, WriteKind::Normal);
    sys.dma.write_reg(4, dst, WriteKind::Normal);
    sys.dma.write_reg(8, count, WriteKind::Normal);
    sys.dma
        .write_reg(12, 1 | (size << 2) | (treq << 17), WriteKind::Normal);
    sys
}

#[test]
fn dma_fifo_and_escape_equivalence() {
    for (source, dest, size, escapes) in [
        (0x2000_0100, 0x2000_0200, 2, false), // SRAM
        (0x2000_0100, 0x5020_0010, 2, false), // PIO0 TXF
        (0x2000_0100, 0x5020_0010, 0, false), // native byte TXF
        (0x2000_0100, 0x5020_0010, 1, false), // native halfword TXF
        (0x2000_0100, 0x5020_001d, 0, false), // byte inside TXF3
        (0x5020_0020, 0x2000_0200, 0, false), // RXF byte pop
        (0x5020_0020, 0x2000_0200, 1, false), // RXF halfword pop
        (0x5020_0020, 0x2000_0200, 2, false), // RXF word pop
        (0x5020_0021, 0x2000_0200, 2, true),  // misaligned RXF uses the full route
        (0x5020_0010, 0x2000_0200, 2, true),  // TXF read
        (0x2000_0100, 0x5020_0020, 2, true),  // RXF write
        (0x2000_0100, 0x4007_0000, 2, true),  // UART0 DR
        (0x2000_0100, 0x4007_0000, 0, true),  // native byte UART0 DR
        (0x2000_0100, 0x5060_0004, 2, true),  // HSTX FIFO
        (0x2000_0100, 0x5020_0000, 0, true),  // PIO control
        (0x5020_0004, 0x2000_0200, 0, true),  // PIO status read
    ] {
        let make = || {
            let mut sys = dma_case(source, dest, 4, size, 0x3f);
            if source & !3 == 0x5020_0020 {
                sys.periph.pio0.fifo[0].rx_push(0x1234_5678);
            }
            sys
        };
        check(make, 8);
        let mut probe = make();
        probe.run_until(Tick(8));
        if escapes {
            assert!(probe.batch_exits() > 0);
        } else {
            assert_eq!(probe.batch_exits(), 0, "{dest:#x} must stay in the window");
        }
    }
}

#[test]
fn dma_completion_irq_lines_equivalence() {
    for line in 0..4u32 {
        for (enabled, nvic_enabled) in [(false, false), (true, false), (true, true)] {
            let make = || {
                let mut sys = dma_case(0x2000_0100, 0x2000_0200, 16, 2, 0x3f);
                if enabled {
                    sys.dma.write_reg(0x404 + line * 0x10, 1, WriteKind::Normal);
                    if nvic_enabled {
                        sys.nvic0.write_reg(0xE000_E100, 1 << (10 + line));
                    }
                }
                sys
            };
            check(make, 20);
            let mut probe = make();
            probe.run_until(Tick(20));
            if enabled {
                assert!(
                    probe.batch_exits() > 0,
                    "line={line} nvic={nvic_enabled} fused={} ints={:x}",
                    probe.fused_ticks(),
                    probe.dma.ints0() | probe.dma.ints1() | probe.dma.ints2() | probe.dma.ints3()
                );
            } else {
                assert!(probe.fused_ticks() > 0);
            }
        }
    }
}

#[test]
fn dma_escape_on_first_window_slot() {
    let make = || {
        let mut sys = parked_loop();
        sys.step_one();
        sys.bus.sram_mut().load(0x2000_0100, &0x55u32.to_le_bytes());
        sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(4, 0x4007_0000, WriteKind::Normal);
        sys.dma.write_reg(8, 1, WriteKind::Normal);
        sys.dma
            .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
        sys
    };
    check(make, 4);
    let mut probe = make();
    let start = probe.current_tick().0;
    probe.run_until(Tick(start + 2));
    assert!(probe.batch_exits() > 0);
}

#[test]
fn dma_irq_completion_with_both_cores_asleep() {
    let make = || {
        let mut sys = dual(&[0xbf20, 0xe7fe], &[0xbf20, 0xe7fe], |_| {});
        sys.step_one();
        sys.bus.sram_mut().load(0x2000_0100, &0x55u32.to_le_bytes());
        sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(8, 1, WriteKind::Normal);
        sys.dma
            .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
        sys.dma.write_reg(0x404, 1, WriteKind::Normal);
        sys
    };
    check(make, 4);
    let mut probe = make();
    let start = probe.current_tick().0;
    probe.run_until(Tick(start + 2));
    assert!(probe.batch_exits() > 0);
    assert_ne!(probe.dma.ints0(), 0);
}

#[test]
fn dma_overwrites_fused_code_and_cpu_memory_accesses() {
    let make_code = || {
        let mut sys = dma_case(0x2000_0100, 0x2000_0000, 1, 1, 0x3f);
        load(&[0x3001, 0xe7fd], 0x2000_0000, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0xe7fd_3002u32.to_le_bytes());
        sys
    };
    check(make_code, 20);
    let mut probe = make_code();
    probe.run_until(Tick(20));
    assert!(reg(&mut probe, 0, 0) >= 10);
    for (code, address) in [
        ([0x6808, 0xe7fd], 0x2000_0200), // read destination
        ([0x6008, 0xe7fd], 0x2000_0100), // overwrite source
        ([0x6008, 0xe7fd], 0x2000_0200), // overwrite destination
    ] {
        let make = || {
            let mut sys = dma_case(0x2000_0100, 0x2000_0200, 32, 2, 0x3f);
            load(&code, 0x2000_0000, &mut sys);
            cpu(&mut sys, 0).reg.r[1] = address;
            sys
        };
        check(make, 32);
    }
}

#[test]
fn dma_pio1_sm2_dreq_wakes_idle_slot() {
    for tx in [true, false] {
        let make = || {
            let mut s = if tx {
                dma_case(0x2000_0100, PIO1_BASE + 0x18, 64, 2, 10)
            } else {
                dma_case(PIO1_BASE + 0x28, 0x2000_0200, 64, 2, 14)
            };
            let pio = &mut s.periph.pio1;
            // Leave idle slots between successive PULLs or PUSHes.
            pio.instr_mem[0] = if tx { 0x80a0 } else { 0x8020 };
            pio.sm_config[2].wrap_top = 0;
            pio.clkdiv[2].int = 3;
            pio.set_ctrl(1 << 2, Tick(0));
            s
        };
        compare_every_tick_n(make, 80);
        let mut s = make();
        s.run_until(Tick(80));
        assert_eq!(s.dma.read_reg(8), if tx { 34 } else { 38 });
    }
}

#[test]
fn dma_pio_paced_and_rearmed_after_step() {
    let make_tx = || {
        let mut sys = dma_case(0x2000_0100, 0x5020_0010, 80, 2, 0);
        // PULL blocks until DMA fills TXF0; the next PIO step consumes it.
        sys.periph.pio0.instr_mem[0] = 0x80a0;
        sys.periph.pio0.instr_mem[1] = 0x0000;
        sys.periph.pio0.sm_config[0].wrap_top = 1;
        sys.periph.pio0.set_ctrl(1, Tick(0));
        sys
    };
    check(make_tx, 80);
    let mut probe = make_tx();
    probe.run_until(Tick(120));
    assert!(probe.fused_ticks() > 80);

    let make_autopull = || {
        let mut sys = dma_case(0x2000_0100, 0x5020_0010, 80, 2, 0);
        let pio = &mut sys.periph.pio0;
        pio.clkdiv[0].frac = 0xc0;
        pio.sm_config[0].autopull = true;
        pio.sm_config[0].pull_threshold = 24;
        arm_pio(pio, &[0x6028], 18, 25, Tick(0)); // OUT X, 8
        sys
    };
    compare_every_tick_n(make_autopull, 140);
    let mut probe = make_autopull();
    for (tick, level, remaining) in [
        (4, 4, 76),
        (18, 3, 76),
        (19, 4, 75),
        (75, 3, 75),
        (76, 4, 74),
    ] {
        probe.run_until(Tick(tick));
        assert_eq!(probe.periph.pio0.fifo[0].tx_level(), level, "tick {tick}");
        assert_eq!(probe.dma.read_reg(8), remaining, "tick {tick}");
    }

    let make_rx = || {
        let mut sys = parked_loop();
        // IN PINS,1; PUSH block makes RX DREQ ready after its PIO step.
        sys.periph.pio0.instr_mem[0] = 0x4001;
        sys.periph.pio0.instr_mem[1] = 0x8020;
        sys.periph.pio0.sm_config[0].wrap_top = 1;
        sys.periph.pio0.set_ctrl(1, Tick(0));
        sys.dma.write_reg(0, 0x5020_0020, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(8, 32, WriteKind::Normal);
        sys.dma
            .write_reg(12, 1 | (2 << 2) | (1 << 6) | (4 << 17), WriteKind::Normal);
        // A second channel waits on a different, permanently empty RX FIFO.
        sys.dma.write_reg(0x40, 0x5020_0024, WriteKind::Normal);
        sys.dma.write_reg(0x44, 0x2000_0300, WriteKind::Normal);
        sys.dma.write_reg(0x48, 32, WriteKind::Normal);
        sys.dma
            .write_reg(0x4c, 1 | (2 << 2) | (1 << 6) | (5 << 17), WriteKind::Normal);
        sys
    };
    check(make_rx, 80);
    compare_every_tick_n(make_rx, 80);
    let mut probe = make_rx();
    // Tick 3 drains the first word. The next idle DMA slot and PUSH coincide at tick 4.
    probe.run_until(Tick(4));
    assert_eq!(probe.periph.pio0.fifo[0].rx_level(), 1);
    assert_eq!(probe.dma.read_reg(8), 31);
    probe.run_until(Tick(5));
    assert!(probe.periph.pio0.fifo[0].rx_empty());
    assert_eq!(probe.dma.read_reg(8), 30);
}

#[test]
fn dma_dual_core_and_sleeping_cores() {
    for (core0, core1) in [
        (&[0xe7feu16][..], &[0xe7feu16][..]),
        (&[0xbf20, 0xe7fe][..], &[0xe7fe][..]),
        (&[0xbf30, 0xe7fe][..], &[0xe7fe][..]),
        (&[0xbf20, 0xe7fe][..], &[0xbf20, 0xe7fe][..]),
        (&[0xe7fe][..], &[0x6008, 0xe7fe][..]),
    ] {
        let make = || {
            let mut sys = dual(core0, core1, |_| {});
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma.write_reg(8, 100, WriteKind::Normal);
            sys.dma
                .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
            cpu(&mut sys, 1).reg.r[1] = 0x2000_0300;
            sys
        };
        check(make, 40);
        let mut probe = make();
        probe.run_until(Tick(120));
        assert!(probe.fused_dual_ticks() > 0);
    }
}

#[test]
fn dma_runs_while_all_cores_sleep() {
    for (dual_core, wfi) in [(false, false), (true, false), (false, true)] {
        let sleep = [if wfi { 0xbf30 } else { 0xbf20 }, 0xe7fd];
        let make = || {
            let mut sys = if dual_core {
                dual(&sleep, &sleep, |_| {})
            } else {
                let mut sys = parked_loop();
                load(&sleep, 0x2000_0000, &mut sys);
                sys
            };
            for i in 0..100u32 {
                sys.bus.sram_mut().write32(0x2000_0100 + i * 4, i + 1);
            }
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma.write_reg(8, 100, WriteKind::Normal);
            sys.dma.write_reg(
                12,
                1 | (2 << 2) | (1 << 4) | (1 << 6) | (0x3f << 17),
                WriteKind::Normal,
            );
            // Completion must escape the sleeping window even without NVIC enable.
            sys.dma.write_reg(0x404, 1, WriteKind::Normal);
            sys
        };
        check(make, 60);
        let mut probe = make();
        probe.run_until(Tick(120));
        assert!(probe.batch_exits() > 0, "dual={dual_core} wfi={wfi}");
    }
}

#[test]
fn dma_breaking_instructions_on_transfer_ticks() {
    let slow = fused_prefix(vec![0xbf40, 0xe7fe]); // SEV exits the quiet interpreter.
    for exiting_core in 0..2 {
        let make = || {
            let parked = [0xe7fe];
            let (c0, c1) = if exiting_core == 0 {
                (&slow[..], &parked[..])
            } else {
                (&parked[..], &slow[..])
            };
            let mut sys = dual(c0, c1, |_| {});
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma.write_reg(8, 100, WriteKind::Normal);
            sys.dma
                .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
            sys
        };
        check(make, 40);
        let mut probe = make();
        probe.run_until(Tick(40));
        assert!(probe.fused_dual_ticks() > 10);
    }
}

#[test]
fn dma_write_invalidates_exclusive_reservation() {
    let exclusive = [0xE852, 0x1F00, 0x3101, 0xE842, 0x1300, 0x18E4, 0xE7F8];
    let make = || {
        let mut sys = single(&exclusive, |s| {
            cpu(s, 0).reg.r[2] = 0x2000_0200;
        });
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
        sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(8, 100, WriteKind::Normal);
        sys.dma
            .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
        sys
    };
    check(make, 50);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 50);
    assert!(reg(&mut probe, 0, 4) > 0);
}

fn arm_pio(block: &mut PioBlock, program: &[u16], divider: u16, pin: u8, tick: Tick) {
    block.instr_mem[..program.len()].copy_from_slice(program);
    block.sm_config[0].set_base = pin;
    block.sm_config[0].set_count = 1;
    block.sm_config[0].in_base = pin;
    block.sm_config[0].out_base = pin;
    block.sm_config[0].wrap_top = (program.len() - 1) as u8;
    block.clkdiv[0].int = divider;
    block.set_ctrl(1, tick);
}

fn pio_loop() -> Rp2350System {
    let mut sys = parked_loop();
    route_pad(&mut sys.periph, 25, 6);
    arm_pio(
        &mut sys.periph.pio0,
        &[0xE081, 0xE001, 0xE000],
        1,
        25,
        Tick(0),
    );
    sys
}

fn check_pio(make: impl Fn() -> Rp2350System) {
    let mut probe = make();
    probe.run_until(Tick(512));
    assert!(probe.batched_ticks() > 0, "running PIO must enter a batch");
    compare(make(), make());
    compare_every_tick(make);
}

#[test]
fn pio_poll_firmware_stays_in_batch() {
    for name in ["pio_ws2812", "pio_uart_tx", "pio_blink"] {
        let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), name)
        else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        let make = || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        };
        compare_every_tick_n(make, 2_000);
        compare(make(), make());
        let (mut reference, mut candidate) = (make(), make());
        for target in [40_000, 100_000] {
            while reference.current_tick().0 < target && !reference.is_halted() {
                reference.step_one();
            }
            candidate.run_until(Tick(target));
            assert_same(&reference, &candidate, &format!("{name} tick {target}"));
        }
        let mut probe = make();
        probe.run_until(Tick(200_000));
        assert!(probe.fused_ticks() > 100_000, "{name}: fused loop ran");
        assert!(
            probe.batch_exits() < 2_000,
            "{name}: too many slow exits: {}",
            probe.batch_exits()
        );
        if name == "pio_blink" {
            assert_eq!(probe.poll_ff_ticks(), 0, "{name}: no poll loop");
        } else {
            assert!(
                probe.poll_ff_ticks() > 100_000,
                "{name}: polling loop fast-forwarded: {}",
                probe.poll_ff_ticks()
            );
        }
    }
}

// ----- PIO status polling fast-forward -----------------------------------

// All encodings below were verified with arm-none-eabi-as / objdump
// (Cortex-M33, Thumb). LDR/BRANCH loops branch to halfword 0.
const SLOW_PULL: [u16; 2] = [0x80A0, 0xBF42]; // PULL block; SET pins [31]
const RX_FIFO_PUSH: [u16; 1] = [0x9F20]; // PUSH block [31]
const FSTAT: u32 = 0x5020_0004;
const TXF_FULL: u32 = 1 << 16;
const TX_STALL: u32 = 1 << 24;
const RX_EMPTY: u32 = 1 << 8;
const PIO0_BASE: u32 = 0x5020_0000;
const PIO1_BASE: u32 = 0x5030_0000;
const PIO2_BASE: u32 = 0x5040_0000;

const POLL_WORD: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x6111, 0xE7FA];
const POLL_BYTE: [u16; 5] = [0x7993, 0x07DB, 0xD4FC, 0x6111, 0xE7FA];
const POLL_HALF: [u16; 5] = [0x88D3, 0x07DB, 0xD4FC, 0x6111, 0xE7FA];
const POLL_FLEVEL: [u16; 6] = [0x68D3, 0x401B, 0x2B04, 0xD0FB, 0x6111, 0xE7F9];
const POLL_FDEBUG: [u16; 6] = [0x6893, 0x420B, 0xD0FC, 0x6091, 0x6113, 0xE7F9];
const POLL_RX: [u16; 6] = [0x6853, 0x420B, 0xD1FC, 0x6A13, 0x6111, 0xE7F9];
const POLL_COUNTER: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x3901, 0xE7FA];
const POLL_SRAM_STORE: [u16; 5] = [0x6853, 0x03DB, 0xD4FC, 0x6021, 0xE7FA];
const POLL_TWO_READS: [u16; 6] = [0x6853, 0x6854, 0x4223, 0xD1FB, 0x6111, 0xE7F9];
const POLL_SRAM_LOAD: [u16; 5] = [0x6853, 0x680C, 0x03DB, 0xD4FB, 0xE7FA];
const POLL_RX_POP: [u16; 4] = [0x6A13, 0x420B, 0xD0FC, 0xE7FB];
const POLL_SPIN: [u16; 4] = [0x6853, 0x420B, 0xD1FC, 0xE7FB];

fn poll_case(code: &[u16], setup: impl Fn(&mut Rp2350System)) -> Rp2350System {
    let mut sys = parked_loop();
    load(code, 0x2000_0000, &mut sys);
    let state = cpu(&mut sys, 0);
    state.reg.set_pc(0x2000_0000);
    state.reg.set_sp_main(0x2008_0000);
    setup(&mut sys);
    sys
}

fn poll_regs(sys: &mut Rp2350System, base: u32, mask: u32, push: u32) {
    let state = cpu(sys, 0);
    state.reg.r[1] = push;
    state.reg.r[2] = base;
    state.reg.r[3] = 0;
    state.reg.r[4] = 0;
    state.reg.r[0] = mask;
}

fn slow_pio(sys: &mut Rp2350System, block: usize, divider: u16) {
    let pio = match block {
        0 => &mut sys.periph.pio0,
        1 => &mut sys.periph.pio1,
        _ => &mut sys.periph.pio2,
    };
    arm_pio(pio, &SLOW_PULL, divider, 25, Tick(0));
}

fn check_poll(make: impl Fn() -> Rp2350System, expect_ff: bool) {
    compare(make(), make());
    compare_every_tick_n(&make, 300);
    let mut probe = make();
    let start = probe.current_tick().0;
    probe.run_until(Tick(start + 20_000));
    if expect_ff {
        assert!(
            probe.poll_ff_ticks() > 10_000,
            "poll loop not fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
    } else {
        assert_eq!(probe.poll_ff_ticks(), 0, "unexpected fast-forward");
    }
}

fn poll_ff_ticks_in(make: impl Fn() -> Rp2350System, ticks: u64) -> u64 {
    let mut probe = make();
    let start = probe.current_tick().0;
    probe.run_until(Tick(start + ticks));
    probe.poll_ff_ticks()
}

/// Compare a `run_until` candidate with a stepped reference at each of
/// `targets` (absolute ticks), without rebuilding either system.
fn compare_poll_ladder(make: impl Fn() -> Rp2350System, targets: &[u64]) {
    let (mut reference, mut candidate) = (make(), make());
    for &target in targets {
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("tick {target}"));
    }
}

/// `ldr r3,[r2]; tst r3,r0; beq <ldr>; str r4,[r1]; adds r4,#1; b <ldr>`: count the laps that
/// see the pin high.
const GPIO_IN_POLL: [u16; 6] = [0x6813, 0x4203, 0xD0FC, 0x600C, 0x3401, 0xE7F9];
const GPIO_IN_POLL_BYTE: [u16; 6] = [0x7813, 0x4203, 0xD0FC, 0x600C, 0x3401, 0xE7F9];

fn gpio_poll(code: &[u16], address: u32, mask: u32) -> Rp2350System {
    poll_case(code, |sys| {
        for pin in 0..3 {
            enable_pad(&mut sys.periph, pin);
        }
        poll_regs(sys, address, mask, 0x2001_0000)
    })
}

/// Input changes between windows, also during the two ticks of the input synchroniser.
#[test]
fn poll_ff_gpio_in_external_input_matches_step_one_and_skips() {
    for (name, code, address, skips) in [
        ("word", GPIO_IN_POLL, 0xD000_0004, true),
        ("byte", GPIO_IN_POLL_BYTE, 0xD000_0004, true),
        ("Non-secure alias", GPIO_IN_POLL, 0xD002_0004, false),
    ] {
        let make = || gpio_poll(&code, address, 4);
        let (mut reference, mut candidate) = (make(), make());
        let levels = [false, true, false, true, true, false];
        for (i, high) in levels.into_iter().cycle().take(60).enumerate() {
            for sys in [&mut reference, &mut candidate] {
                sys.set_gpio_drive(4, if high { 4 } else { 0 });
            }
            let wait = if i % 5 == 0 { 400 } else { 0 };
            let until = candidate.current_tick().0 + 1 + (i as u64 * 7) % 23 + wait;
            while reference.current_tick().0 < until {
                reference.step_one();
            }
            candidate.run_until(Tick(until));
            assert_same(&reference, &candidate, &format!("{name} {i}"));
        }
        let ticks = candidate.poll_ff_ticks();
        assert_eq!(ticks > 1000, skips, "{name}: {ticks}");
        if skips {
            assert!(cpu(&mut candidate, 0).reg.r[4] > 0, "{name}: never high");
        }
    }
}

/// PIO drives the pin that the CPU polls.
#[test]
fn poll_ff_gpio_in_driven_by_pio_matches_step_one_and_skips() {
    for divider in [1, 3, 50] {
        let make = || {
            let mut sys = gpio_poll(&GPIO_IN_POLL, 0xD000_0004, 2);
            route_pad(&mut sys.periph, 1, 6);
            // set pindirs,1; set pins,1 [31]; nop [31]; set pins,0 [31]; nop [31]
            let program = [0xE081, 0xFF01, 0xBF42, 0xFF00, 0xBF42];
            arm_pio(&mut sys.periph.pio0, &program, divider, 1, Tick(0));
            sys
        };
        compare(make(), make());
        compare_every_tick_n(make, 600);
        let mut probe = make();
        probe.run_until(Tick(30_000));
        assert!(cpu(&mut probe, 0).reg.r[4] > 0, "div {divider}: never high");
        let ticks = probe.poll_ff_ticks();
        assert!(ticks > 1000, "div {divider}: {ticks}");
    }
}

#[test]
fn poll_ff_word_byte_half_and_aliases_match_step_one() {
    for divider in [1, 3] {
        for (name, code, address) in [
            ("word", &POLL_WORD[..], FSTAT),
            ("byte", &POLL_BYTE[..], FSTAT + 2),
            ("half", &POLL_HALF[..], FSTAT + 2),
            ("xor", &POLL_WORD[..], FSTAT + 0x1000),
            ("set", &POLL_WORD[..], FSTAT + 0x2000),
            ("clr", &POLL_WORD[..], FSTAT + 0x3000),
        ] {
            let make = || {
                poll_case(code, |sys| {
                    slow_pio(sys, 0, divider);
                    poll_regs(sys, address & !0xFFF, 1, 0x55);
                })
            };
            let mut probe = make();
            let start = probe.current_tick().0;
            probe.run_until(Tick(start + 20_000));
            assert!(
                probe.poll_ff_ticks() > 10_000,
                "{name} div {divider}: {}",
                probe.poll_ff_ticks()
            );
            check_poll(make, true);
        }
    }
}

#[test]
fn poll_ff_flevel_and_fractional_clkdiv_match_step_one() {
    for frac in [0u8, 0x80, 0xA0, 0xFF] {
        let make = || {
            poll_case(&POLL_FLEVEL, |sys| {
                slow_pio(sys, 0, 2);
                sys.periph.pio0.clkdiv[0].frac = frac;
                poll_regs(sys, PIO0_BASE, 0xF, 0x55);
            })
        };
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_fdebug_and_other_blocks_match_step_one() {
    let make = || {
        poll_case(&POLL_FDEBUG, |sys| {
            slow_pio(sys, 0, 1);
            slow_pio(sys, 1, 7);
            poll_regs(sys, PIO0_BASE, 0, TX_STALL);
        })
    };
    check_poll(make, true);

    for (name, block, base) in [("pio1", 1usize, PIO1_BASE), ("pio2", 2, PIO2_BASE)] {
        let make = move || {
            poll_case(&POLL_WORD, move |sys| {
                slow_pio(sys, block, 3);
                slow_pio(sys, 0, 5);
                poll_regs(sys, base, TXF_FULL, 0x55);
            })
        };
        let mut probe = make();
        let start = probe.current_tick().0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.poll_ff_ticks() > 10_000,
            "{name}: {}",
            probe.poll_ff_ticks()
        );
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_rx_not_empty_and_far_pio_deadline_match_step_one() {
    let make = || {
        poll_case(&POLL_RX, |sys| {
            arm_pio(&mut sys.periph.pio0, &RX_FIFO_PUSH, 3, 25, Tick(0));
            poll_regs(sys, PIO0_BASE, 0, RX_EMPTY);
        })
    };
    check_poll(make, true);

    // SM0 disabled; SM1 at clkdiv 0xFFFF keeps the next deadline far away.
    let make = || {
        poll_case(&POLL_SPIN, |sys| {
            let pio = &mut sys.periph.pio1;
            pio.instr_mem[0] = 0xA042; // MOV y, y
            pio.clkdiv[0].int = 0xFFFF;
            pio.set_ctrl(1, Tick(0));
            poll_regs(sys, PIO0_BASE, 0, TXF_FULL);
        })
    };
    check_poll(make, true);
}

fn mpu_region(sys: &mut Rp2350System, n: u32, base: u32, limit: u32, ap: u32, xn: bool) {
    use mimop_rp2350::mpu::{ctrl, reg};
    sys.mpu0.write(reg::MAIR0, 0x44);
    sys.mpu0.write(reg::RNR, n);
    sys.mpu0.write(reg::RBAR, base | (ap << 1) | xn as u32);
    sys.mpu0.write(reg::RLAR, (limit & !0x1F) | 1);
    sys.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
}

#[test]
fn poll_ff_mpu_permitted_accesses_match_step_one() {
    for unprivileged in [false, true] {
        let make = move || {
            poll_case(&POLL_WORD, |sys| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                mpu_region(sys, 0, 0x2000_0000, 0x2000_0FFF, 0b01, false);
                mpu_region(sys, 1, PIO0_BASE, PIO0_BASE + 0xFFF, 0b01, true);
                if unprivileged {
                    cpu(sys, 0).reg.set_control(1);
                }
            })
        };
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_rejects_non_fixed_points() {
    type RejectCase = (&'static [u16], Box<dyn Fn(&mut Rp2350System)>);
    let cases: Vec<RejectCase> = vec![
        (
            &POLL_COUNTER,
            Box::new(|sys: &mut Rp2350System| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 1_000_000);
            }),
        ),
        (
            &POLL_SRAM_STORE,
            Box::new(|sys: &mut Rp2350System| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                cpu(sys, 0).reg.r[4] = 0x2000_1000;
            }),
        ),
        (
            &POLL_TWO_READS,
            Box::new(|sys: &mut Rp2350System| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            }),
        ),
        (
            &POLL_SRAM_LOAD,
            Box::new(|sys: &mut Rp2350System| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                cpu(sys, 0).reg.r[1] = 0x2000_1000;
            }),
        ),
    ];
    for (code, setup) in &cases {
        let make = || poll_case(code, setup);
        check_poll(make, false);
    }
}

#[test]
fn poll_ff_side_effect_and_shared_bus_never_skip() {
    let make = || {
        poll_case(&POLL_RX_POP, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, 1, 0x55);
        })
    };
    check_poll(make, false);

    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma.write_reg(8, 50_000, WriteKind::Normal);
            sys.dma
                .write_reg(12, 1 | (2 << 2) | (0x3f << 17), WriteKind::Normal);
        })
    };
    check_poll(make, false);

    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            load(&[0xE7FE], 0x2000_0400, sys);
            sys.launch_core1(0x2000_0400, 0x2007_0000, 0x2000_2000);
        })
    };
    check_poll(make, false);
}

#[test]
fn poll_ff_mpu_denied_access_still_matches() {
    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            mpu_region(sys, 0, 0x2000_0000, 0x2000_0FFF, 0b01, false);
            cpu(sys, 0).reg.set_control(1);
        })
    };
    check_poll(make, false);
}

#[test]
fn poll_ff_self_modifying_lap_between_windows_matches_step_one() {
    // The sixth not-full exit rewrites `bmi` at 0x2000_0004 to `bpl` and
    // re-enters the loop with the same CPU state. A stale memo would skip
    // the old lap over code that now takes a different branch.
    const SELF_MOD: [u16; 17] = [
        0x6853, 0x03DB, 0xD4FC, 0x6111, 0x682E, 0x3601, 0x602E, 0x2E06, 0xD101, 0x6826, 0x803E,
        0xF8D8, 0x3000, 0x03DB, 0xF8D9, 0x6000, 0xE7EE,
    ];
    let make = || {
        poll_case(&SELF_MOD, |sys| {
            slow_pio(sys, 0, 20);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            let state = cpu(sys, 0);
            state.reg.r[4] = 0x2000_0104;
            state.reg.r[5] = 0x2000_0100;
            state.reg.r[6] = 0;
            state.reg.r[7] = 0x2000_0004;
            state.reg.r[8] = 0x2000_0108;
            state.reg.r[9] = 0x2000_010C;
            sys.bus.sram_mut().write32(0x2000_0100, 0);
            sys.bus.sram_mut().write32(0x2000_0104, 0xD0FC); // bpl instead of bmi
            sys.bus.sram_mut().write32(0x2000_0108, 1 << 16);
            sys.bus.sram_mut().write32(0x2000_010C, 0);
        })
    };
    compare(make(), make());
    compare_every_tick_n(make, 300);
    let mut probe = make();
    let start = probe.current_tick().0;
    probe.run_until(Tick(start + 20_000));
    assert!(probe.poll_ff_ticks() > 100);
}

#[test]
fn poll_ff_different_entry_register_after_exit_matches_step_one() {
    // On the first not-full exit the loop switches its poll base from PIO0
    // to PIO1, so the second loop is entered with a different `r2` and the
    // proof must be rebuilt (with a different address and read value).
    const SWITCH_BASE: [u16; 6] = [0x6853, 0x03DB, 0xD4FC, 0x6111, 0x6822, 0xE7F9];
    let make = || {
        poll_case(&SWITCH_BASE, |sys| {
            slow_pio(sys, 0, 1);
            slow_pio(sys, 1, 3);
            for value in 0..4 {
                sys.periph.pio0.fifo[0].tx_push(value);
                sys.periph.pio1.fifo[0].tx_push(value);
            }
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            let state = cpu(sys, 0);
            state.reg.r[4] = 0x2000_0104;
            sys.bus.sram_mut().write32(0x2000_0104, PIO1_BASE);
        })
    };
    check_poll(make, true);
}

#[test]
fn poll_ff_mpu_reprogrammed_between_windows_matches_step_one() {
    // The 32-bit MOV at 0x2000_001E has its second halfword at 0x2000_0020.
    // After the MPU is reprogrammed to mark that halfword execute-never,
    // the lap can no longer be proven; a memo from the old MPU must not be
    // reused even though the CPU state and the PIO read are unchanged.
    const MPU_LOOP: [u16; 8] = [
        0x6853, 0x03DB, 0xE7FF, 0xEA4F, 0x0303, 0xD4F9, 0x6111, 0xE7F7,
    ];
    let make = || {
        let mut sys = parked_loop();
        load(&MPU_LOOP, 0x2000_0018, &mut sys);
        let state = cpu(&mut sys, 0);
        state.reg.set_pc(0x2000_0018);
        state.reg.set_sp_main(0x2008_0000);
        slow_pio(&mut sys, 0, 20);
        poll_regs(&mut sys, PIO0_BASE, TXF_FULL, 0x55);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(200));
    assert!(probe.poll_ff_ticks() > 10);

    let run_ladder = |targets: &[u64]| {
        let (mut reference, mut candidate) = (make(), make());
        for &target in targets {
            while reference.current_tick().0 < target && !reference.is_halted() {
                reference.step_one();
            }
            candidate.run_until(Tick(target));
            assert_same(&reference, &candidate, &format!("tick {target}"));
            if target == 200 {
                for sys in [&mut reference, &mut candidate] {
                    mpu_region(sys, 0, 0x2000_0000, 0x2000_001F, 0b01, false);
                    mpu_region(sys, 1, 0x2000_0020, 0x2000_003F, 0b01, true);
                    mpu_region(sys, 2, PIO0_BASE, PIO0_BASE + 0xFFF, 0b01, true);
                }
            }
        }
    };
    run_ladder(&[200, 201, 207, 256, 512, 1024, 3000]);
    // The short ladder never asks for a fast-forward under the new MPU
    // (windows after 200 are shorter than POLL_FF_MIN_TICKS and the core
    // faults around 203). Jump straight past that boundary so a new window
    // really tries to prove/reuse a lap with the reprogrammed policy.
    run_ladder(&[200, 3000]);
}

#[test]
fn poll_ff_with_timer_alarms_armed() {
    // TIMER0 counts microseconds; one microsecond is SYS_CLK_HZ / 1_000_000
    // = 150 virtual ticks (soc/rp2350/src/timer.rs).
    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            sys.periph.timer0.write(Tick(0), 0x40, 0); // INTE: alarms armed but masked
            for (offset, us) in [(0x10, 20), (0x14, 60), (0x18, 120)] {
                sys.periph.timer0.write(Tick(0), offset, us);
            }
        })
    };
    let ff = poll_ff_ticks_in(make, 20_000);
    assert!(ff > 5_000, "alarms armed: poll fast-forward was {ff}");
    check_poll(make, true);
}

// Verified with `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` +
// `arm-none-eabi-objdump -d`:
//   ldr r0,=0x400B003C; movs r1,#1; str r1,[r0];
//   ldr r2,=0x20010000; ldr r3,[r2]; adds r3,#1; str r3,[r2]; bx lr; .ltorg
// r0-r3 are exception-stacked, so the handler cannot disturb the poll loop's
// registers. Literal pool: TIMER0 INTR (W1C) and the SRAM counter address.
const TIMER_IRQ_HANDLER: [u16; 12] = [
    0x4803, 0x2101, 0x6001, 0x4A03, 0x6813, 0x3301, 0x6013, 0x4770, 0x003C, 0x400B, 0x0000, 0x2001,
];

// Verified with the same assembler/objdump:
//   ldr r0,=0x400B003C; movs r1,#1; str r1,[r0];
//   ldr r2,=0x400B0028 (TIMERAWL on RP2350); ldr r3,[r2]; adds r3,#<period>;
//   ldr r1,=0x400B0010 (ALARM0); str r3,[r1];
//   ldr r2,=0x20010000; ldr r3,[r2]; adds r3,#1; str r3,[r2]; bx lr; .ltorg
// `adds r3,#period` encodings: 3=3303, 7=3307, 41=3329, 100=3364.
const TIMER_REARM_HANDLER: [u16; 22] = [
    0x4806, 0x2101, 0x6001, 0x4A06, 0x6813, 0x3303, 0x4905, 0x600B, 0x4A05, 0x6813, 0x3301, 0x6013,
    0x4770, 0x0000, 0x003C, 0x400B, 0x0028, 0x400B, 0x0010, 0x400B, 0x0000, 0x2001,
];

#[test]
fn poll_ff_timer_irq_mid_skip() {
    for &us in &[3u32, 7, 13, 41, 100] {
        let make = || {
            let mut sys = single(&POLL_WORD, |sys| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                sys.nvic0.write_reg(0x100, 1); // enable TIMER_IRQ_0
                sys.periph.timer0.write(Tick(0), 0x40, 1); // INTE: alarm 0
                sys.periph.timer0.write(Tick(0), 0x10, us); // ALARM0 at now+us
            });
            load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
            vector(&mut sys, 16, 0x2000_0200);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(20_000));
        let count = probe.bus.sram().read32(0x2001_0000).unwrap();
        assert!(count > 0, "{us} us: TIMER_IRQ_0 handler never ran");
        let ff = probe.poll_ff_ticks();
        assert!(ff > 5_000, "{us} us: poll fast-forward was {ff}");
        compare(make(), make());
        compare_every_tick_n(make, 300);
    }

    let mut rearm = TIMER_REARM_HANDLER;
    for divider in [1u16, 3, 20] {
        for period in [3u8, 7, 41, 100] {
            rearm[5] = 0x3300 | u16::from(period);
            let handler = rearm;
            let make = move || {
                let mut sys = single(&POLL_WORD, |sys| {
                    slow_pio(sys, 0, divider);
                    poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                    sys.nvic0.write_reg(0x100, 1);
                    sys.periph.timer0.write(Tick(0), 0x40, 1);
                    sys.periph.timer0.write(Tick(0), 0x10, u32::from(period));
                });
                load(&handler, 0x2000_0200, &mut sys);
                vector(&mut sys, 16, 0x2000_0200);
                sys
            };
            compare_poll_ladder(make, &[997, 4001, 9999, 20_000]);
            let mut probe = make();
            // 60k ticks = 400 us, so even the 100 us period fires 3 times.
            probe.run_until(Tick(60_000));
            let count = probe.bus.sram().read32(0x2001_0000).unwrap();
            assert!(
                count >= 3,
                "div {divider}, period {period}: handler ran {count} times"
            );
            let ff = poll_ff_ticks_in(make, 20_000);
            assert!(
                ff > 5_000,
                "div {divider}, period {period}: poll fast-forward was {ff}"
            );
            compare(make(), make());
            compare_every_tick_n(make, 300);
        }
    }
}

#[test]
fn poll_ff_systick_irq_mid_skip() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for rvr in [63u32, 200, 999, 1500] {
        let make = move || {
            let mut sys = single(&POLL_WORD, |sys| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                cpu(sys, 0).reg.r[5] = 0;
                sys.scs0.systick_write(SYST_RVR, rvr, 0);
                sys.scs0
                    .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
            });
            // adds r5,#1; bx lr -- r5 is not exception-stacked, so the
            // handler's increments survive into the poll loop.
            load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
            vector(&mut sys, 15, 0x2000_0200);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(20_000));
        let fired = reg(&mut probe, 0, 5);
        let ff = probe.poll_ff_ticks();
        assert!(fired > 0, "RVR {rvr}: SysTick handler never ran");
        if rvr == 63 {
            assert!(fired > 100, "RVR {rvr}: only {fired} SysTick fires");
        }
        assert!(ff > 5_000, "RVR {rvr}: poll fast-forward was {ff}");
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_ite_in_loop_matches_step_one() {
    // Verified: ldr r3,[r2,#4]; tst r3,r0; ite ne; movne r5,#1; moveq r5,#2;
    // bne.n loop; str r1,[r2,#0x10]; b.n loop.
    const ITE_LOOP: [u16; 8] = [
        0x6853, 0x4203, 0xBF14, 0x2501, 0x2502, 0xD1F9, 0x6111, 0xE7F7,
    ];
    let make = || {
        poll_case(&ITE_LOOP, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
        })
    };
    let ff = poll_ff_ticks_in(make, 20_000);
    assert!(ff > 5_000, "ITE loop: poll fast-forward was {ff}");
    compare(make(), make());
    compare_every_tick_n(make, 300);
}

#[test]
fn poll_ff_read_inside_itt_matches_step_one() {
    // Verified: cmp r6,#0; itt eq; ldreq r3,[r2,#4];
    // movseq.w r3,r3,lsl #15; bmi.n loop; str r1,[r2,#0x10]; b.n loop.
    // The read is inside the IT block, so a window can start/prove the lap
    // with nonzero ITSTATE after that read retires.
    const ITT_LOOP: [u16; 8] = [
        0x2E00, 0xBF04, 0x6853, 0xEA5F, 0x33C3, 0xD4F9, 0x6111, 0xE7F7,
    ];
    let make = || {
        poll_case(&ITT_LOOP, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            cpu(sys, 0).reg.r[6] = 0;
        })
    };
    let ff = poll_ff_ticks_in(make, 20_000);
    assert!(ff > 5_000, "ITT loop: poll fast-forward was {ff}");
    check_poll(make, true);
}

#[test]
fn poll_ff_vfp_in_loop_matches_step_one_but_never_skips() {
    // Verified: ldr r3,[r2,#4]; vmov s0,r3; vmov r3,s0; lsls r3,r3,#15;
    // bmi.n loop; str r1,[r2,#0x10]; b.n loop.
    const VFP_LOOP: [u16; 9] = [
        0x6853, 0xEE00, 0x3A10, 0xEE10, 0x3A10, 0x03DB, 0xD4F8, 0x6111, 0xE7F6,
    ];
    let make = || {
        poll_case(&VFP_LOOP, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            sys.scs0.write(0xD88, 0x00F0_0000); // CPACR: CP10/CP11 full access
        })
    };
    let ff = poll_ff_ticks_in(make, 20_000);
    assert_eq!(
        ff, 0,
        "VFP reads CPACR through read_sysreg32, which PollProbeBus rejects"
    );
    check_poll(make, false);
}

#[test]
fn poll_ff_mpu_address_boundaries_match_step_one() {
    for (name, poll_base, region_base, region_limit, unprivileged, expect_ff) in [
        (
            "region starts above FSTAT, unprivileged",
            PIO0_BASE,
            PIO0_BASE + 0x20,
            PIO0_BASE + 0xFFF,
            true,
            false,
        ),
        (
            "region starts above FSTAT, privileged",
            PIO0_BASE,
            PIO0_BASE + 0x20,
            PIO0_BASE + 0xFFF,
            false,
            true,
        ),
        (
            "tight region covers FSTAT, unprivileged",
            PIO0_BASE,
            PIO0_BASE,
            PIO0_BASE + 0x1F,
            true,
            true,
        ),
        (
            "region misses the XOR alias, unprivileged",
            PIO0_BASE + 0x1000,
            PIO0_BASE,
            PIO0_BASE + 0xFFF,
            true,
            false,
        ),
    ] {
        let make = move || {
            poll_case(&POLL_WORD, |sys| {
                slow_pio(sys, 0, 1);
                poll_regs(sys, poll_base, TXF_FULL, 0x55);
                // Code region stays executable; PIO is AP=0b01, XN (as in
                // poll_ff_mpu_permitted_accesses_match_step_one).
                mpu_region(sys, 0, 0x2000_0000, 0x2000_0FFF, 0b01, false);
                mpu_region(sys, 1, region_base, region_limit, 0b01, true);
                if unprivileged {
                    cpu(sys, 0).reg.set_control(1);
                }
            })
        };
        let ff = poll_ff_ticks_in(make, 20_000);
        if expect_ff {
            assert!(ff > 5_000, "{name}: poll fast-forward was {ff}");
        } else {
            assert_eq!(ff, 0, "{name}: unexpected fast-forward");
        }
        check_poll(make, expect_ff);
    }
}

#[test]
fn poll_ff_handler_mode_poll_loop_matches_step_one() {
    for divider in [1u16, 3] {
        let make = move || {
            // Thread code just spins; the IRQ0 handler is the polling loop.
            let mut sys = single(&[0xE7FE], |sys| {
                slow_pio(sys, 0, divider);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
                sys.nvic0.write_reg(0x100, 1); // ISER: enable IRQ0
                sys.nvic0.write_reg(0x200, 1); // ISPR: pend IRQ0
            });
            load(&POLL_WORD, 0x2000_0200, &mut sys);
            vector(&mut sys, 16, 0x2000_0200);
            sys
        };
        let ff = poll_ff_ticks_in(make, 20_000);
        assert!(
            ff > 5_000,
            "Handler-mode loop with divider {divider}: poll fast-forward was {ff}"
        );
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_32bit_load_loop_matches_step_one() {
    // Verified: ldr.w r3,[r2,#4]; nop; lsls r3,r3,#15; bmi.n loop;
    // str r1,[r2,#0x10]; b.n loop.
    const LDR_W_LOOP: [u16; 7] = [0xF8D2, 0x3004, 0xBF00, 0x03DB, 0xD4FA, 0x6111, 0xE7F8];
    for divider in [1u16, 3] {
        let make = move || {
            poll_case(&LDR_W_LOOP, |sys| {
                slow_pio(sys, 0, divider);
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            })
        };
        let ff = poll_ff_ticks_in(make, 20_000);
        assert!(
            ff > 5_000,
            "32-bit LDR with divider {divider}: poll fast-forward was {ff}"
        );
        check_poll(make, true);
    }
}

#[test]
fn poll_ff_windows_end_between_reads() {
    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
        })
    };
    compare_poll_ladder(
        make,
        &[5_000, 5_001, 5_002, 5_003, 5_033, 5_034, 9_999, 10_000],
    );
    compare_every_tick_n(make, 200);
    let ff = poll_ff_ticks_in(make, 20_000);
    assert!(ff > 5_000, "poll fast-forward was {ff}");
}

#[test]
fn poll_ff_unarmed_without_pollable_read() {
    // pio_loop() keeps a PIO state machine running, but the CPU only spins
    // in `b .`: no PIO status read ever arms the fast-forward hint.
    let make = pio_loop;
    compare(make(), make());
    compare_every_tick_n(make, 200);
    let mut probe = make();
    probe.run_until(Tick(20_000));
    assert_eq!(probe.poll_ff_ticks(), 0, "no pollable read happened");
    assert!(probe.fused_ticks() > 10_000, "quiet PIO ticks must fuse");
}

#[test]
fn poll_ff_pull_noblock_per_tick_sm() {
    // 0x8080 = PULL noblock, wrapped to itself: the SM touches its FIFO on
    // every PIO tick, so the polled status can change inside any lap. Only
    // require agreement with step_one; whether a lap is provable (and thus
    // whether fast-forward happens) is not the point of this case.
    for divider in [1u16, 2] {
        let make = move || {
            poll_case(&POLL_WORD, |sys| {
                arm_pio(&mut sys.periph.pio0, &[0x8080], divider, 25, Tick(0));
                poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            })
        };
        compare(make(), make());
        compare_every_tick_n(make, 200);
    }
}

#[test]
fn poll_ff_mpu_privilege_drop_between_windows_matches_step_one() {
    // When the FIFO drains, the loop programs a region that denies PIO to
    // unprivileged code, drops privilege with MSR CONTROL + ISB and re-enters
    // the poll. The read now faults, so no lap may be skipped past it.
    const MPU_DROP: [u16; 25] = [
        0x6853, 0x03DB, 0xD4FC, 0x6111, 0xF8D9, 0x6000, 0xF8C8, 0x6004, 0xF8D9, 0x6004, 0xF8C8,
        0x6008, 0xF8D9, 0x6008, 0xF8C8, 0x600C, 0x2603, 0xF8C8, 0x6000, 0x2601, 0xF386, 0x8814,
        0xF3BF, 0x8F6F, 0xE7E6,
    ];
    let make = || {
        poll_case(&MPU_DROP, |sys| {
            slow_pio(sys, 0, 1);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
            let state = cpu(sys, 0);
            state.reg.r[8] = 0xE000_ED94;
            state.reg.r[9] = 0x2000_0200;
            sys.bus.sram_mut().write32(0x2000_0200, 0);
            sys.bus.sram_mut().write32(0x2000_0204, PIO0_BASE | 0x03);
            sys.bus.sram_mut().write32(0x2000_0208, PIO0_BASE + 0x0FE1);
        })
    };
    check_poll(make, false);
}

fn pio_cpu_access(code: &[u16], address: u32, routed: bool, sm_enabled: bool) -> Rp2350System {
    let mut sys = if sm_enabled {
        pio_loop()
    } else {
        parked_loop()
    };
    load(code, 0x2000_0000, &mut sys);
    let state = cpu(&mut sys, 0);
    state.reg.set_pc(0x2000_0000);
    state.reg.r[0] = 0x55;
    state.reg.r[1] = address;
    if routed {
        sys.periph
            .pio0
            .write_reg(0x170, 1 << 8, WriteKind::Normal, Tick(0));
        // Direct fixture writes bypass the MMIO refresh of PIO interrupt routing.
        mimop::state::RestoreState::rebuild_caches(&mut sys.periph);
    }
    sys
}

#[test]
fn pio_local_accesses_and_barriers() {
    for (code, address, routed, enabled, should_break) in [
        (&[0x6808u16, 0xE7FD][..], 0x5020_0004, false, true, false),
        (&[0x6808, 0xE7FD], 0x5020_000c, false, true, false),
        (&[0x6808, 0xE7FD], 0x5020_0008, false, true, false),
        (&[0x6808, 0xE7FD], 0x5020_0020, false, true, false),
        (&[0x6008, 0xE7FD], 0x5020_0010, false, true, false),
        (&[0x7008, 0xE7FD], 0x5020_0010, false, true, false),
        (&[0x8008, 0xE7FD], 0x5020_0010, false, true, false),
        (&[0x6008, 0xE7FD], 0x5020_1010, false, true, false), // XOR alias TXF
        (&[0x6008, 0xE7FD], 0x5020_2010, false, true, false), // SET alias TXF
        (&[0x6008, 0xE7FD], 0x5020_3010, false, true, false), // CLR alias TXF
        (&[0x6808, 0xE7FD], 0x5020_0004, false, false, false),
        (&[0x6008, 0xE7FD], 0x5020_0010, false, false, false),
        (&[0x6808, 0xE7FD], 0x5020_0020, true, false, true),
        (&[0x6008, 0xE7FD], 0x5020_0010, true, false, true),
        (&[0x6008, 0xE7FD], 0x5020_0000, false, false, true),
        (&[0x7008, 0xE7FD], 0x5020_0000, false, false, true),
        (&[0x8008, 0xE7FD], 0x5020_0000, false, false, true),
        (&[0x6008, 0xE7FD], 0x5020_00d8, false, false, true),
        (&[0x7008, 0xE7FD], 0x5020_00d8, false, false, true),
        (&[0x6008, 0xE7FD], 0x5020_00c8, false, false, true),
        (&[0x6008, 0xE7FD], 0x5020_0030, false, false, true),
    ] {
        let make = || pio_cpu_access(code, address, routed, enabled);
        compare_every_tick(make);
        let mut probe = make();
        probe.run_until(Tick(500));
        if should_break {
            assert!(
                probe.batch_exits() > 20,
                "{address:#x} must break: {}",
                probe.batch_exits()
            );
        } else {
            assert!(
                probe.batch_exits() < 4,
                "{address:#x} must stay local: {}",
                probe.batch_exits()
            );
        }
    }
}

#[test]
fn pio_multistore_break_then_local_txf_still_exits_batch() {
    let make = || {
        // STMIA writes FLEVEL (a barrier) before the adjacent local TXF0.
        let mut sys = pio_cpu_access(&[0xC105, 0x3908, 0xE7FC], 0x5020_000c, false, true);
        cpu(&mut sys, 0).reg.r[2] = 0x37;
        sys
    };
    compare_every_tick(make);
    let mut probe = make();
    probe.run_until(Tick(180));
    assert!(probe.batch_exits() > 20, "first STMIA access must break");
}

#[test]
fn pio_fifo_side_effects_and_host_gpio_pokes() {
    let rx_release = || {
        let mut sys = pio_cpu_access(&[0x6808, 0xE7FD], 0x5020_0020, false, true);
        arm_pio(&mut sys.periph.pio0, &[0x4001, 0x8020], 1, 25, Tick(0));
        for value in 0..4 {
            assert!(sys.periph.pio0.fifo[0].rx_push(value));
        }
        sys
    };
    compare_every_tick(rx_release);
    let mut probe = pio_cpu_access(&[0x6808, 0xE7FD], 0x5020_0020, false, false);
    probe.run_until(Tick(120));
    assert_ne!(
        probe.periph.pio0.fdebug & (1 << 8),
        0,
        "empty RXF reads set RXUNDER"
    );

    let tx_full = || {
        let mut sys = pio_cpu_access(&[0x6008, 0xE7FD], 0x5020_0010, false, false);
        for value in 0..4 {
            assert!(sys.periph.pio0.fifo[0].tx_push(value));
        }
        sys
    };
    compare_every_tick(tx_full);
    let mut probe = tx_full();
    probe.run_until(Tick(120));
    assert_ne!(
        probe.periph.pio0.fdebug & (1 << 16),
        0,
        "full TXF sets TXOVER"
    );

    let host_poke = || {
        let mut sys = pio_loop();
        route_pad(&mut sys.periph, 0, 5); // GPIO0 switches to SIO
        sys.periph.sio.gpio.set_out(1);
        sys.periph.sio.gpio.set_oe(1);
        sys
    };
    compare_every_tick(host_poke);
    compare(host_poke(), host_poke());
}

#[test]
fn dual_core_cpu_only_txf_keeps_gpio_settled() {
    for writer in 0..2 {
        let make = || {
            let (a, b): (&[u16], &[u16]) = if writer == 0 {
                (&[0x6008, 0xE7FD], &[0xE7FE])
            } else {
                (&[0xE7FE], &[0x6008, 0xE7FD])
            };
            dual(a, b, |sys| {
                cpu(sys, writer).reg.r[0] = 0x55;
                cpu(sys, writer).reg.r[1] = 0x5020_0010;
                route_pad(&mut sys.periph, 0, 5);
                sys.periph.sio.gpio.set_out(1);
                sys.periph.sio.gpio.set_oe(1);
            })
        };
        compare_every_tick(make);
        compare(make(), make());
        let mut probe = make();
        probe.run_until(Tick(100));
        assert!(probe.fused_dual_ticks() > 0);
    }
}

#[test]
fn pio_oe_only_changes_are_resolved() {
    let make = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 0, 6);
        arm_pio(
            &mut sys.periph.pio0,
            &[0xE001, 0xE081, 0xE080],
            1,
            0,
            Tick(0),
        );
        arm_pio(&mut sys.periph.pio1, &[0x4001, 0x8020], 1, 0, Tick(0));
        sys
    };
    let mut probe = make();
    let mut seen = [false; 2];
    for _ in 0..12 {
        probe.step_one();
        seen[(probe.resolved_gpio.oe() & 1) as usize] = true;
    }
    assert!(seen.into_iter().all(|v| v));
    check_pio(make);
}

#[test]
fn pio1_only_inline_window() {
    let make = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 0, 7); // GPIO0 = PIO1
        arm_pio(
            &mut sys.periph.pio1,
            &[0xE081, 0xE001, 0xE000],
            1,
            0,
            Tick(0),
        );
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 460, "PIO1 ticks must fuse");
    check_pio(make);
}

#[test]
fn pio2_only_inline_window() {
    let make = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 0, 8); // GPIO0 = PIO2
        arm_pio(
            &mut sys.periph.pio2,
            &[0xE081, 0xE001, 0xE000],
            1,
            0,
            Tick(0),
        );
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 460, "PIO2 ticks must fuse");
    check_pio(make);
}

#[test]
fn pio_toggle_feedback_and_cross_block() {
    let mut toggles = pio_loop();
    let mut levels = Vec::new();
    for _ in 0..8 {
        toggles.step_one();
        levels.push(toggles.resolved_gpio.out() & (1 << 25) != 0);
    }
    assert!(levels.contains(&true) && levels.contains(&false));
    let mut fused = pio_loop();
    fused.run_until(Tick(512));
    assert!(fused.fused_ticks() > 460, "quiet PIO ticks must fuse");
    check_pio(pio_loop);
    check_pio(|| {
        let mut sys = pio_loop();
        arm_pio(
            &mut sys.periph.pio0,
            &[0xE081, 0xE001, 0x20B9, 0x4019, 0xE000, 0x2039],
            1,
            25,
            Tick(0),
        );
        sys
    });
    check_pio(|| {
        let mut sys = pio_loop();
        arm_pio(
            &mut sys.periph.pio1,
            &[0x20B9, 0x4019, 0x2039, 0x4019],
            3,
            25,
            Tick(0),
        );
        arm_pio(&mut sys.periph.pio2, &[0x4019, 0x20B9], 5, 25, Tick(0));
        sys
    });
}

#[test]
fn pio_stalls_cpu_mmio_sleep_and_multicore() {
    for instruction in [0x80A0, 0xC020] {
        check_pio(|| {
            let mut sys = pio_loop();
            arm_pio(&mut sys.periph.pio0, &[instruction], 1, 25, Tick(0));
            sys
        });
    }
    let mut stalled = pio_loop();
    arm_pio(&mut stalled.periph.pio0, &[0x80A0], 1, 25, Tick(0));
    stalled.run_until(Tick(10));
    assert_ne!(stalled.periph.pio0.fdebug & (1 << 24), 0);
    stalled.run_until(Tick(512));
    assert!(stalled.fused_ticks() > 460, "stalled PIO must fuse");
    for (code, addr) in [
        (&[0x6808u16, 0xE7FD][..], 0xD000_0004),
        (&[0x6008u16, 0xE7FD][..], 0x5020_0010),
        (&[0x6808u16, 0xE7FD][..], 0x5020_0020),
        (&[0x6808u16, 0xE7FD][..], 0x5020_0004),
    ] {
        let make = || {
            let mut sys = pio_loop();
            let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
            sys.bus.sram_mut().load(0x2000_0000, &bytes);
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.reg.r[0] = 1;
            state.reg.r[1] = addr;
            sys
        };
        compare_every_tick(make);
    }
    for sleep in [0xBF20u16, 0xBF30] {
        let make = || {
            let mut sys = pio_loop();
            sys.bus.sram_mut().load(0x2000_0000, &sleep.to_le_bytes());
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(512));
        assert!(probe.fused_ticks() > 0, "sleep entry must fuse");
        assert!(probe.batched_ticks() > 460, "sleeping PIO must batch");
        check_pio(make);
    }
    check_pio(|| {
        let mut sys = pio_loop();
        sys.launch_core1(0x2000_0000, 0x2007_0000, 0x2000_2000);
        sys
    });
}

#[test]
fn pio_fused_slow_exit_and_gpio_mmio() {
    let sev = || {
        let mut sys = pio_loop();
        // SEV; B <SEV>.
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x40, 0xBF, 0xFD, 0xE7]);
        sys
    };
    let mut probe = sev();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 460, "SEV loop must fuse");
    compare_every_tick(sev);

    let gpio = || {
        let mut sys = pio_loop();
        // STR r0,[r1]; LDR r2,[r3]; B <self>.
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x08, 0x60, 0x1A, 0x68, 0xFE, 0xE7]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.r[0] = 1 << 25;
        state.reg.r[1] = 0xD000_0010; // SIO GPIO_OUT
        state.reg.r[3] = 0xD000_0004; // SIO GPIO_IN
        sys
    };
    let mut probe = gpio();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 100, "branch ticks must fuse");
    compare_every_tick(gpio);

    let pre_resolve = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 0, 5); // GPIO0 = SIO
        sys.periph.sio.write(0, 0x030, 1); // GPIO0 output enable
        arm_pio(&mut sys.periph.pio0, &[0x4001], 1, 0, Tick(0)); // IN PINS, 1
        // STR r0,[r1]; LDR r2,[r3]; B <self>.
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x08, 0x60, 0x1A, 0x68, 0xFE, 0xE7]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.r[0] = 1;
        state.reg.r[1] = 0xD000_0010;
        state.reg.r[3] = 0xD000_0004;
        sys
    };
    let mut probe = pre_resolve();
    probe.step_one();
    assert_ne!(probe.periph.pio0.last_gpio_in() & 1, 0);
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 100, "PIO input loop must fuse");
    compare_every_tick(pre_resolve);

    let pio_write = || {
        let mut sys = pio_loop();
        arm_pio(&mut sys.periph.pio0, &[0x80A0], 1, 25, Tick(0)); // PULL BLOCK
        // STR r0,[r1]; B <self>.
        sys.bus
            .sram_mut()
            .load(0x2000_0000, &[0x08, 0x60, 0xFE, 0xE7]);
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.r[0] = 1;
        state.reg.r[1] = 0x5020_0010; // PIO0 TXF0
        sys
    };
    let mut probe = pio_write();
    probe.run_until(Tick(512));
    assert!(
        probe.fused_ticks() > 100,
        "PIO register write must resume fusion"
    );
    compare_every_tick(pio_write);
}

#[test]
fn pio_fifo_mmio_consumes_and_produces() {
    for tx in [true, false] {
        let make = || {
            let mut sys = pio_loop();
            let program: &[u16] = if tx {
                &[0x80A0, 0x6001]
            } else {
                &[0x4019, 0x8020]
            };
            arm_pio(&mut sys.periph.pio0, program, 1, 25, Tick(0));
            let code: &[u16] = if tx {
                &[0x6008, 0x681A, 0xE7FC]
            } else {
                &[0x6808, 0x681A, 0xE7FC]
            };
            let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
            sys.bus.sram_mut().load(0x2000_0000, &bytes);
            let CpuCore::Arm(state) = &mut sys.core0 else {
                unreachable!()
            };
            state.reg.r[0] = 1;
            state.reg.r[1] = if tx { 0x5020_0010 } else { 0x5020_0020 };
            state.reg.r[3] = 0x5020_0004;
            sys
        };
        compare_every_tick(make);
        compare(make(), make());
    }
}

#[test]
fn dual_core_keeps_tick_order() {
    compare(dual_core_loop(), dual_core_loop());
    compare_every_tick(dual_core_loop);
}

fn dual_core_loop() -> Rp2350System {
    let mut sys = parked_loop();
    sys.launch_core1(0x2000_0000, 0x2007_0000, 0x2000_2000);
    sys
}

fn booting_dual_core() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_3000, &0xE7FEu16.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_2004, &0x2000_3001u32.to_le_bytes());
    let prog: [u16; 13] = [
        0x6001, 0x6839, 0x6002, 0x683A, 0x6003, 0x683B, 0x6004, 0x683C, 0x6005, 0x683D, 0x6006,
        0x683E, 0xE7FE,
    ];
    let bytes: Vec<u8> = prog.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(0x2000_0000, &bytes);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.set_pc(0x2000_0000);
    state.reg.set_sp_main(0x2008_0000);
    state.reg.r[0] = 0xD000_0054;
    state.reg.r[7] = 0xD000_0058;
    state.reg.r[1..=6].copy_from_slice(&[0, 0, 1, 0x2000_2000, 0x2007_8000, 0x2000_3001]);
    sys
}

#[test]
fn core1_launch_from_fifo_stays_on_same_tick() {
    let mut probe = booting_dual_core();
    for _ in 0..11 {
        probe.step_one();
    }
    assert!(probe.core1_is_running());
    compare_every_tick(booting_dual_core);
    compare(booting_dual_core(), booting_dual_core());
}

fn last_boot_word() -> Rp2350System {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_3000, &[0x01, 0x30, 0xFD, 0xE7]);
    sys.bus
        .sram_mut()
        .load(0x2000_2004, &0x2000_3001u32.to_le_bytes());
    for word in [0, 0, 1, 0x2000_2000, 0x2007_8000] {
        sys.dispatch_sio_fifo_write_for_test(0, word);
        sys.periph.sio.fifo.read_rd(0);
    }
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &[0x01, 0x60, 0xFE, 0xE7]);
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!()
    };
    state.reg.set_pc(0x2000_0000);
    state.reg.set_sp_main(0x2008_0000);
    state.reg.r[0] = 0xD000_0054;
    state.reg.r[1] = 0x2000_3001;
    sys
}

#[test]
fn final_fifo_word_launches_core1_during_a_batch() {
    compare_every_tick(last_boot_word);
}

#[test]
fn paced_uart_arrival_interrupts_cpu_only_window() {
    let mut a = parked_loop();
    let mut b = parked_loop();
    for sys in [&mut a, &mut b] {
        sys.set_uart_rx_baud_override(0, Some(115_200));
        sys.push_uart_rx_paced(0, b'X');
    }
    compare(a, b);
}

fn paced_uart_tx(port: usize, poll: bool) -> Rp2350System {
    let mut sys = parked_loop();
    let uart = if port == 0 {
        &mut sys.periph.uart0
    } else {
        &mut sys.periph.uart1
    };
    uart.write(0x024, 1);
    uart.write(0x028, 0);
    uart.write(0x02c, (3 << 5) | if poll { 0 } else { 1 << 4 });
    uart.write(0x030, 0x101);
    uart.write(0, b'X' as u32);
    if !poll {
        uart.write(0, b'Y' as u32);
    }
    sys
}

#[test]
fn uart_tx_wire_deadline_interrupts_quiet_window_on_both_ports() {
    for port in 0..2 {
        let a = paced_uart_tx(port, false);
        let fr = if port == 0 {
            a.periph.uart0.read(0x18)
        } else {
            a.periph.uart1.read(0x18)
        };
        assert_ne!(fr & 1, 0);
        compare(a, paced_uart_tx(port, false));
    }
}

#[test]
fn uart_tx_busy_poll_observes_frame_completion_on_both_ports() {
    for (port, base) in [0x4007_0000, 0x4007_8000].into_iter().enumerate() {
        // LDR / LDRB / LDRH r1,[r0]; TST r1,r2; BNE loop; BKPT
        for (ldr, alias, mask) in [(0x6801, 0, 8), (0x7801, 0, 32), (0x8801, 0x2000, 32)] {
            let make = || {
                let mut sys = paced_uart_tx(port, true);
                let uart = if port == 0 {
                    &mut sys.periph.uart0
                } else {
                    &mut sys.periph.uart1
                };
                uart.commit_due_tx(0);
                if mask == 32 {
                    // Keep TXFF high until X leaves the shift register.
                    uart.write(0, b'Y' as u32);
                }
                assert_ne!(uart.read(0x18) & mask, 0);
                load(&[ldr, 0x4211, 0xD1FC, 0xBE00], 0x2000_0000, &mut sys);
                cpu(&mut sys, 0).reg.r[0] = base + alias + 0x18;
                cpu(&mut sys, 0).reg.r[2] = mask;
                sys
            };
            compare(make(), make());
            compare_every_tick_n(make, 510);
            let mut sys = make();
            sys.run_until(Tick(510));
            assert!(sys.is_halted());
            assert_eq!(reg(&mut sys, 0, 1) & mask, 0);
            assert_ne!(reg(&mut sys, 0, 1) & (1 << 7), 0);
            assert!(sys.fused_ticks() > 480);
            assert!(sys.batch_exits() <= 1, "exits {}", sys.batch_exits());
        }
    }
}

#[test]
fn uart_rx_poll_observes_arrival_and_timeout_on_both_ports() {
    // 8N1 at 10 Mbaud gives 15 ticks per bit. Both deadlines coincide
    // with a load on the three-instruction poll loop.
    const ARRIVAL: u64 = 10 * 15;
    const TIMEOUT: u64 = ARRIVAL + 32 * 15;
    const RXFE: u32 = 1 << 4;
    const RT: u32 = 1 << 6;
    for (port, base) in [0x4007_0000, 0x4007_8000].into_iter().enumerate() {
        for (offset, mask, branch, expected, due) in [
            (0x18, RXFE, 0xd1fc, 0, ARRIVAL),
            (0x3c, RT, 0xd0fc, RT, TIMEOUT),
            (0x40, RT, 0xd0fc, RT, TIMEOUT),
        ] {
            let make = || {
                let mut sys = single(&[0x6801, 0x4211, branch, 0xbe00], |s| {
                    cpu(s, 0).reg.r[0] = base + offset;
                    cpu(s, 0).reg.r[2] = mask;
                });
                let uart = if port == 0 {
                    &mut sys.periph.uart0
                } else {
                    &mut sys.periph.uart1
                };
                uart.write(0x24, 1);
                uart.write(0x2c, 0x70);
                uart.write(0x30, 0x201);
                if offset == 0x40 {
                    uart.write(0x38, RT);
                }
                assert_ne!(uart.read(offset) & mask, expected);
                sys.set_uart_rx_baud_override(port as u8, Some(10_000_000));
                assert!(sys.push_uart_rx_paced(port as u8, b'X').is_accepted());
                sys
            };
            compare_every_tick_n(make, due + 8);
            let mut sys = make();
            sys.run_until(Tick(due + 8));
            assert!(sys.is_halted());
            assert_eq!(reg(&mut sys, 0, 1) & mask, expected);
            assert!(sys.batch_exits() <= 1, "exits {}", sys.batch_exits());
            assert!(sys.fused_ticks() > due * 9 / 10);
        }
    }
}

#[test]
fn uart_clock_refresh_breaks_poll_window_once() {
    let make = || {
        let mut sys = parked_loop();
        for (addr, value) in [(0x4004_800c, 1), (0x4004_8000, 0x00fa_baa0)] {
            mimop_rp2350::sysctrl::write(&mut sys.periph, addr, value, WriteKind::Normal, 0);
        }
        assert_eq!(sys.periph.sysctrl.xosc.stable_at(), Some(3200));
        for _ in 0..3180 {
            sys.step_one();
        }
        load(&[0x6801, 0xE7FD], 0x2000_0400, &mut sys);
        cpu(&mut sys, 0).reg.set_pc(0x2000_0400);
        cpu(&mut sys, 0).reg.r[0] = 0x4007_0018;
        sys
    };
    check(make, 40);
    let mut sys = make();
    sys.run_until(Tick(3220));
    assert_eq!(sys.batch_exits(), 1);
}

#[test]
fn destructive_reads_exit_poll_window() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for (addr, ldr) in [
        (0x4007_0000, 0x6801),
        (0x4007_0001, 0x7801),
        (0xe000_e010, 0x6801),
        (0xd000_0058, 0x6801),
    ] {
        let make = || {
            let mut sys = Rp2350System::new();
            match addr {
                0x4007_0000 | 0x4007_0001 => {
                    sys.periph.uart0.inject_rx(42);
                    assert_eq!(sys.periph.uart0.read(0x18) & (1 << 4), 0);
                }
                0xe000_e010 => {
                    sys.scs0.systick_write(SYST_RVR, 9, 0);
                    sys.scs0
                        .systick_write(SYST_CSR, csr::ENABLE | csr::CLKSOURCE, 0);
                }
                _ => {
                    // ROM-flash permits a settled, masked FIFO IRQ inside a window.
                    sys.set_boot_mode(BootMode::RomFlash(rom_flash_pwm_rom(false)))
                        .unwrap();
                    cpu(&mut sys, 1).reg.set_pc(0x180);
                    sys.dispatch_sio_fifo_write_for_test(1, 42);
                }
            }
            load(&fused_prefix(vec![ldr, 0xE7FE]), 0x2000_0000, &mut sys);
            cpu(&mut sys, 0).reg.set_pc(0x2000_0000);
            cpu(&mut sys, 0).reg.r[0] = addr;
            sys
        };
        check(make, 18);
        let mut sys = make();
        sys.run_until(Tick(18));
        assert_eq!(sys.batch_exits(), 1, "{addr:#x}");
        let value = reg(&mut sys, 0, 1);
        match addr {
            0xe000_e010 => {
                assert_ne!(value & csr::COUNTFLAG, 0);
                assert_eq!(sys.scs0.systick_read(SYST_CSR, 18) & csr::COUNTFLAG, 0);
            }
            0x4007_0000 | 0x4007_0001 => {
                // UARTDR lane 1 has no error flags for a clean byte.
                assert_eq!(value, if addr == 0x4007_0000 { 42 } else { 0 });
                assert_ne!(sys.periph.uart0.read(0x18) & (1 << 4), 0);
            }
            _ => {
                assert_eq!(value, 42);
                assert_eq!(sys.periph.sio.read(0, 0x50) & 1, 0);
            }
        }
    }
}

#[test]
fn timer_raw_poll_stays_in_window_across_alarm() {
    for (base, irq) in [
        (0x400b_0000, None),
        (0x400b_8000, None),
        (0x400b_0000, Some(0)),
        (0x400b_8000, Some(4)),
    ] {
        let make = || {
            // LDR r1,[r0]; CMP r1,#4; BLO loop; BKPT
            let mut sys = single(&[0x6801, 0x2904, 0xD3FC, 0xBE00], |s| {
                cpu(s, 0).reg.r[0] = base + 0x28;
            });
            if let Some(irq) = irq {
                sys.nvic0.write_reg(0x100, 1 << irq);
                let timer = if irq == 0 {
                    &mut sys.periph.timer0
                } else {
                    &mut sys.periph.timer1
                };
                timer.write(Tick(0), 0x40, 1);
                timer.write(Tick(0), 0x10, 2);
                let mut handler = TIMER_IRQ_HANDLER;
                // The W1C literal must target the timer that raised the IRQ.
                handler[8] = (base + 0x3c) as u16;
                load(&handler, 0x2000_0200, &mut sys);
                vector(&mut sys, 16 + irq, 0x2000_0200);
            }
            sys
        };
        compare_every_tick_n(make, 610);
        let mut sys = make();
        sys.run_until(Tick(610));
        assert!(sys.is_halted());
        assert_eq!(reg(&mut sys, 0, 1), 4);
        assert_eq!(
            sys.bus.sram().read32(PROBES[0]),
            Some(u32::from(irq.is_some()))
        );
        assert!(sys.batch_exits() < 6, "exits {}", sys.batch_exits());
        assert!(sys.fused_ticks() > 400);
    }
}

#[test]
fn timer_latched_poll_stays_in_window_across_wrap() {
    let make = || {
        // TIMELR at tick 149, TIMEHR at 150 must still see the old high word.
        let mut code = vec![0xbf00; 149];
        code.extend([0x68c1, 0x6882, 0x2a01, 0xd1fb, 0xbe00]);
        single(&code, |s| {
            cpu(s, 0).reg.r[0] = 0x400b_2000;
            s.periph.timer0.write(Tick(0), 0x04, u32::MAX);
            s.periph.timer0.write(Tick(0), 0x00, 0);
        })
    };
    compare_every_tick_n(make, 160);
    let mut sys = make();
    sys.run_until(Tick(152));
    assert_eq!(reg(&mut sys, 0, 1), u32::MAX);
    assert_eq!(reg(&mut sys, 0, 2), 0);
    assert_eq!(sys.batch_exits(), 0);
    sys.run_until(Tick(160));
    assert!(sys.is_halted());
    assert_eq!(reg(&mut sys, 0, 2), 1);
}

#[test]
fn fifo_status_poll_stays_in_window_until_peer_push() {
    // LDR r2,[r0,#0x50]; LSRS r2,#1; BCC loop; BKPT
    let poll = [0x6d02, 0x0852, 0xd3fc, 0xbe00];
    for peer in [false, true] {
        let make = || {
            let mut sys = if peer {
                let mut push = vec![0xbf00; 120];
                push.extend([0x6541, 0xe7fe]);
                dual(&poll, &push, |s| {
                    cpu(s, 1).reg.r[0] = 0xd000_0000;
                    cpu(s, 1).reg.r[1] = 42;
                })
            } else {
                single(&poll, |_| {})
            };
            cpu(&mut sys, 0).reg.r[0] = 0xd000_0000;
            sys
        };
        check(make, 130);
        let mut sys = make();
        sys.run_until(Tick(130));
        assert_eq!(sys.is_halted(), peer);
        assert_eq!(sys.batch_exits(), u64::from(peer));
        assert!(sys.fused_ticks() + sys.fused_dual_ticks() >= 118);
    }
}

// ---------------------------------------------------------------------------
// Lockstep dual core (DESIGN.md §12 "バッチ実行"): with core 1 running, a
// batched tick still runs core 0's instruction, then core 1's, and handles
// SEV / WFE / FIFO events right after each one; only the settle phase is
// skipped. These cases compare *both* cores' architectural state, NVIC /
// SCS / MPU, sleep + event state and the global monitor against
// `step_one`, and check that the batch path actually ran.
// ---------------------------------------------------------------------------

const PROBES: [u32; 4] = [0x2001_0000, 0x2001_0004, 0x2001_0008, 0x2000_0100];
const CORE1_CODE: u32 = 0x2000_0400;

/// Debug-format every piece of state the dual-core batch path could
/// plausibly diverge on. SRAM is compared separately.
fn state(sys: &Rp2350System) -> String {
    let mut rec = SnapshotRecorder::new();
    rec.capture_with_probes(sys, "state", &PROBES);
    let p = &sys.periph;
    let mut s = format!(
        "{:?}\ncpu0 {:?}\ncpu1 {:?}\nhalt {:?}\ncore1 {}\n",
        rec.all(),
        sys.core0,
        sys.core1,
        sys.halt_reason(),
        sys.core1_is_running(),
    );
    for core in 0..2 {
        s += &format!(
            "core{core} wfe {} wfi {} event {}\n",
            sys.is_wfe_sleeping(core),
            sys.is_wfi_sleeping(core),
            sys.event_register(core),
        );
    }
    s += &format!(
        "nvic0 {:?}\nnvic1 {:?}\nscs0 {:?}\nscs1 {:?}\nmpu0 {:?}\nmpu1 {:?}\n",
        sys.nvic0, sys.nvic1, sys.scs0, sys.scs1, sys.mpu0, sys.mpu1
    );
    s += &format!(
        "sio {:?}\ntimer0 {:?}\ntimer1 {:?}\nuart0 {:?}\nuart1 {:?}\nmonitor {:?}\n",
        p.sio, p.timer0, p.timer1, p.uart0, p.uart1, sys.global_monitor
    );
    // Profile counters are all zero unless built with `--features profile`.
    s += &format!(
        "resolved {:?} {:?}\nrcp {:?}\nprofile {:?}\n",
        sys.resolved_gpio,
        sys.resolved_gpio_hi,
        sys.rcp_fault(),
        sys.profile
    );
    s
}

#[cfg(feature = "profile")]
fn assert_profile_same(reference: &Rp2350System, candidate: &Rp2350System, what: &str) {
    assert_eq!(
        reference.profile.irq_entries, candidate.profile.irq_entries,
        "{what}"
    );
    assert_eq!(
        reference.profile.cpu_stalls, candidate.profile.cpu_stalls,
        "{what}"
    );
    assert_eq!(
        reference.profile.dma_stalls, candidate.profile.dma_stalls,
        "{what}"
    );
    assert_eq!(
        reference.profile.bus_reads, candidate.profile.bus_reads,
        "{what}"
    );
    assert_eq!(
        reference.profile.bus_writes, candidate.profile.bus_writes,
        "{what}"
    );
    assert_eq!(
        reference.profile.gpio_resolves, candidate.profile.gpio_resolves,
        "{what}"
    );
    assert_eq!(
        reference.profile.total_steps, candidate.profile.total_steps,
        "{what}"
    );
    assert_eq!(
        reference.profile.cpu_steps, candidate.profile.cpu_steps,
        "{what}"
    );
    assert_eq!(
        reference.profile.irq_checks, candidate.profile.irq_checks,
        "{what}"
    );
    assert_eq!(
        reference.profile.timer_settles, candidate.profile.timer_settles,
        "{what}"
    );
}

fn assert_same(reference: &Rp2350System, candidate: &Rp2350System, what: &str) {
    assert_eq!(reference.current_tick(), candidate.current_tick(), "{what}");
    assert_apb_same(reference, candidate);
    #[cfg(feature = "profile")]
    assert_profile_same(reference, candidate, what);
    assert_eq!(state(reference), state(candidate), "{what}");
    let a = reference.bus.sram();
    let b = candidate.bus.sram();
    assert_eq!((a.base(), a.size()), (b.base(), b.size()), "{what}");
    // Dense quantum boundaries compare the entire SRAM. Keep word-level
    // diagnostics for mismatches without decoding every matching word.
    if a.as_slice() == b.as_slice() {
        return;
    }
    for offset in (0..a.size()).step_by(4) {
        let addr = a.base() + offset as u32;
        assert_eq!(a.read32(addr), b.read32(addr), "{what}, addr {addr:#x}");
    }
}

const LADDER: [u64; 18] = [
    1, 2, 3, 7, 31, 63, 64, 65, 127, 128, 255, 256, 512, 1024, 3000, 6000, 10_000, 20_000,
];

/// Compare a `run_until` candidate against a continuously stepped
/// reference on [`LADDER`], then against a fresh candidate run to every
/// tick of the first `every` ticks (so a window ends at each tick).
fn check(make: impl Fn() -> Rp2350System, every: u64) {
    let (mut reference, mut candidate) = (make(), make());
    let start = reference.current_tick().0;
    for target in LADDER.map(|t| start + t) {
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("tick {target}"));
    }
    let mut reference = make();
    for tick in start + 1..=start + every {
        reference.step_one();
        let mut candidate = make();
        candidate.run_until(Tick(tick));
        assert_same(&reference, &candidate, &format!("every-tick {tick}"));
    }
}

fn load(code: &[u16], at: u32, sys: &mut Rp2350System) {
    let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(at, &bytes);
}

fn cpu(sys: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::cpu::CpuState {
    let c = if core == 0 {
        &mut sys.core0
    } else {
        &mut sys.core1
    };
    let CpuCore::Arm(state) = c else {
        unreachable!()
    };
    state
}

fn nvic(sys: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::nvic::Nvic {
    if core == 0 {
        &mut sys.nvic0
    } else {
        &mut sys.nvic1
    }
}

fn scs(sys: &mut Rp2350System, core: usize) -> &mut mimop_rp2350::scs::Scs {
    if core == 0 {
        &mut sys.scs0
    } else {
        &mut sys.scs1
    }
}

fn reg(sys: &mut Rp2350System, core: usize, r: usize) -> u32 {
    cpu(sys, core).reg.r[r]
}

/// Point exception `number`'s vector (shared table at 0x2000_1000) at
/// `handler`.
fn vector(sys: &mut Rp2350System, number: u32, handler: u32) {
    sys.bus
        .sram_mut()
        .load(0x2000_1000 + number * 4, &(handler | 1).to_le_bytes());
}

/// Core 0 runs `core0` at 0x2000_0000, core 1 runs `core1` at
/// [`CORE1_CODE`] (launched directly; both cores share the vector table at
/// 0x2000_1000); `setup` then adjusts registers or peripherals.
// Table 371. Throughput checks require uninterrupted processor clocks.
fn light_sleep(s: &mut Rp2350System) {
    s.scs0.eppb_write(8, 1);
    s.scs1.eppb_write(8, 1);
}

fn dual(core0: &[u16], core1: &[u16], setup: impl Fn(&mut Rp2350System)) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load(core0, 0x2000_0000, &mut sys);
    load(core1, CORE1_CODE, &mut sys);
    let c0 = cpu(&mut sys, 0);
    c0.reg.set_pc(0x2000_0000);
    c0.reg.set_sp_main(0x2004_0000);
    sys.scs0.write(0xD08, 0x2000_1000);
    sys.launch_core1(CORE1_CODE | 1, 0x2003_0000, 0x2000_1000);
    setup(&mut sys);
    sys
}

/// Run one `step_one` first so the host pokes a test makes afterwards are
/// what the very next `run_until` tick sees.
fn settled(mut sys: Rp2350System) -> Rp2350System {
    sys.step_one();
    sys
}

/// `adds r4,#1; b <adds>`
const COUNTER: [u16; 2] = [0x3401, 0xE7FD];

#[test]
fn dual_one_awake_store_and_sev() {
    let sleeper = [0xbf20, 0x3501, 0xe7fe];
    let mut worker = vec![0x3301; 48];
    worker.extend([0x6013, 0xbf40, 0xe7fe]);
    for awake in [1, 0] {
        let make = || {
            let (a, b) = if awake == 0 {
                (&worker[..], &sleeper[..])
            } else {
                (&sleeper[..], &worker[..])
            };
            dual(a, b, |s| {
                cpu(s, awake).reg.r[2] = 0x2001_0000;
            })
        };
        let mut probe = checked_run(make, 57);
        assert_eq!(reg(&mut probe, 1 - awake, 5), 1);
        let mut probe = make();
        probe.run_until(Tick(49));
        assert!(probe.is_wfe_sleeping(1 - awake));
        assert!(probe.fused_dual_ticks() > 40);
        assert!(probe.block_ticks() > 0);
        assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(48));
        // Table 371 adds five restart cycles. CPU0's SEV precedes CPU1's slot. CPU1's SEV must wait for the next CPU0 slot.
        probe.run_until(Tick(55));
        assert_eq!(reg(&mut probe, 1 - awake, 5), u32::from(awake == 0));
        probe.run_until(Tick(56));
        assert_eq!(reg(&mut probe, 1 - awake, 5), 1);
    }
}

#[test]
fn dual_one_awake_core1_mmio_exit() {
    // SIO CPUID exposes a stale core-0 bus binding. The MMIO exit must
    // finish the tick without giving either CPU another instruction.
    let mut code = vec![0x3301; 16];
    code.extend([0x6810, 0x3301, 0xe7fe]);
    let make = || {
        dual(&[0xbf30, 0xe7fe], &code, |s| {
            cpu(s, 1).reg.r[2] = 0xd000_0000;
        })
    };
    let mut probe = checked_run(make, 20);
    assert!(probe.fused_dual_ticks() > 10);
    assert!(probe.is_wfi_sleeping(0));
    assert_eq!(reg(&mut probe, 1, 0), 1);
}

/// `str r3,[r2]; adds r3,#1; b <str>`
const STORE_LOOP: [u16; 3] = [0x6013, 0x3301, 0xE7FC];

#[test]
fn dual_core_batch_path_is_taken() {
    let mut sys = dual(&[0xE7FE], &[0xE7FE], |_| {});
    sys.run_until(Tick(100_000));
    assert!(sys.fused_dual_ticks() > 90_000);
    assert!(
        sys.batched_ticks() >= 99_000,
        "dual parked loop batched only {} of 100000 ticks",
        sys.batched_ticks()
    );
    let mut sys = dual(&COUNTER, &COUNTER, |_| {});
    sys.run_until(Tick(10_000));
    assert!(sys.fused_dual_ticks() > 9_000);
    assert_eq!(reg(&mut sys, 0, 4), 5_000, "core0 ran every tick");
    assert_eq!(reg(&mut sys, 1, 4), 5_000, "core1 ran every tick");
    check(|| dual(&COUNTER, &COUNTER, |_| {}), 300);
    if let Some(elf) =
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "dualcore_idle")
    {
        let make = || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            sys
        };
        let mut sys = make();
        sys.run_until(Tick(100_000));
        assert!(sys.fused_dual_ticks() > 90_000);
        assert!(sys.core1_is_running());
        assert!(
            sys.batched_ticks() >= 90_000,
            "dualcore_idle batched only {} of 100000 ticks",
            sys.batched_ticks()
        );
        check(make, 200);
    }
}

#[test]
fn fused_core1_rcp_uses_its_own_port() {
    let make = || {
        dual(&[0xE7FE], &[0xEE30, 0x3710, 0xE7FE], |sys| {
            sys.scs1.write(0xD88, 0x0000_C000);
            sys.rcp.cores[1].salt_valid = true;
        })
    };
    compare_every_tick_n(make, 16);
    let mut sys = make();
    sys.run_until(Tick(16));
    assert!(sys.fused_dual_ticks() > 0);
    assert_eq!(reg(&mut sys, 1, 3), mimop_rp2350::cpu::rcp::RCP_TRUE);
}

// Check launch boundaries, several hash/FIFO rounds, and the driver's warmup.
fn dual_core_compute_firmware(name: &str, pio: bool) {
    use object::{Object, ObjectSymbol};

    let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), name) else {
        return;
    };
    let file = object::File::parse(elf.as_slice()).unwrap();
    let result = file
        .symbols()
        .find(|s| s.name() == Ok("result"))
        .unwrap()
        .address() as u32;
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys
    };
    check(make, 300);

    let (mut reference, mut candidate) = (make(), make());
    let mut changes = 0;
    let mut previous = 0;
    let mut levels = [false; 2];
    for target in LADDER {
        while reference.current_tick().0 < target {
            reference.step_one();
            assert!(
                !reference.is_halted(),
                "{name}: {:?}",
                reference.halt_reason()
            );
            let hash = reference.bus.sram().read32(result).unwrap();
            changes += usize::from(hash != previous);
            previous = hash;
            if reference.core1_is_running() {
                levels[usize::from(reference.resolved_gpio.out() & (1 << 25) != 0)] = true;
            }
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("{name} tick {target}"));
        let (a, b) = (&reference.periph.pio0, &candidate.periph.pio0);
        assert_eq!(format!("{:?}", a.sm), format!("{:?}", b.sm));
        assert_eq!(format!("{:?}", a.fifo), format!("{:?}", b.fifo));
        assert_eq!(
            (a.next_due(), a.fdebug, a.irq_flags, a.last_gpio_in()),
            (b.next_due(), b.fdebug, b.irq_flags, b.last_gpio_in())
        );
    }
    assert!(changes >= 3, "{name}: only {changes} completed hash rounds");
    assert!(candidate.core1_is_running());
    if pio {
        assert!(
            levels.into_iter().all(|v| v),
            "GPIO25 must toggle with core1 running"
        );
    }
    candidate.run_until(Tick(200_000));
    assert!(candidate.core1_is_running());
    assert!(!candidate.is_halted());
    let before = candidate.batched_ticks();
    let fused_before = candidate.fused_dual_ticks();
    let paired_before = candidate.dual_quantum_ticks();
    let hash = candidate.bus.sram().read32(result);
    candidate.run_until(Tick(2_200_000));
    assert!(!candidate.is_halted());
    assert_ne!(
        hash,
        candidate.bus.sram().read32(result),
        "steady-state progress"
    );
    let batched = candidate.batched_ticks() - before;
    assert!(candidate.fused_dual_ticks() - fused_before >= 1_800_000);
    let paired = candidate.dual_quantum_ticks() - paired_before;
    eprintln!(
        "{name}: {paired} paired ticks, {} commits, {} rollbacks",
        candidate.dual_quantum_commits(),
        candidate.dual_quantum_rollbacks()
    );
    if !pio {
        assert!(paired > 1_000_000);
    }
    eprintln!(
        "{name}: batched {:.4}% after 200k warmup",
        100.0 * batched as f64 / 2_000_000.0
    );
    assert!(
        batched >= 1_800_000,
        "{name}: batched {batched} of 2000000 ticks"
    );
}

#[test]
fn dual_core_compute_firmware_equivalence() {
    dual_core_compute_firmware("dualcore_compute", false);
}

#[test]
fn dual_core_pio_firmware_equivalence() {
    dual_core_compute_firmware("dualcore_pio", true);
}

/// Both cores run [`STORE_LOOP`], to the same SRAM word and to different
/// words.
#[test]
fn dual_core_sram_stores() {
    for core1_addr in [0x2001_0000u32, 0x2001_0004] {
        let make = || {
            dual(&STORE_LOOP, &STORE_LOOP, |s| {
                cpu(s, 0).reg.r[2] = 0x2001_0000;
                cpu(s, 1).reg.r[2] = core1_addr;
            })
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.fused_dual_ticks() > 0);
        assert!(probe.batched_ticks() >= 2_900, "{core1_addr:#x}: batched");
        check(make, 300);
    }
}

/// One core increments a word with an LDREX / STREX loop (counting failed
/// STREXes in r4) while the other stores to the same word every third
/// tick: the plain store clears the reservation through the global monitor
/// on batched ticks. Both directions.
#[test]
fn exclusive_reservation_lost_to_other_core_inside_batch() {
    // ldrex r1,[r2]; adds r1,#1; strex r3,r1,[r2]; adds r4,r4,r3; b <ldrex>
    let exclusive = [0xE852, 0x1F00, 0x3101, 0xE842, 0x1300, 0x18E4, 0xE7F8];
    for core in 0..2 {
        eprintln!("core{core} holds the reservation");
        let make = || {
            let (c0, c1) = if core == 0 {
                (&exclusive[..], &STORE_LOOP[..])
            } else {
                (&STORE_LOOP[..], &exclusive[..])
            };
            dual(c0, c1, |s| {
                cpu(s, 0).reg.r[2] = 0x2001_0000;
                cpu(s, 1).reg.r[2] = 0x2001_0000;
            })
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.fused_dual_ticks() > 0);
        assert!(probe.batched_ticks() >= 2_900, "batched");
        let failures = reg(&mut probe, core, 4);
        assert!(failures > 100, "STREX failed only {failures} times");
        check(make, 300);
    }
}

/// SEV from one core wakes the other's WFE: core 0's SEV lets core 1 run on
/// the same tick, core 1's SEV lets core 0 run on the next tick.
#[test]
fn sev_wakes_the_other_core_inside_a_batch() {
    // nop x5; sev; b <first nop>
    let sender: Vec<u16> = [0xBF00u16; 5].into_iter().chain([0xBF40, 0xE7F8]).collect();
    // wfe; adds r4,#1; b <wfe>
    let waiter = [0xBF20u16, 0x3401, 0xE7FC];
    for core0_sends in [true, false] {
        eprintln!("core0 sends: {core0_sends}");
        let make = || {
            if core0_sends {
                dual(&sender, &waiter, light_sleep)
            } else {
                dual(&waiter, &sender, light_sleep)
            }
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.fused_dual_ticks() > 0);
        let woken = reg(&mut probe, core0_sends as usize, 4);
        assert!(woken > 300, "waiter woken {woken} times");
        assert!(probe.batched_ticks() >= 2_900, "batched");
        check(make, 300);
    }
}

/// SIO FIFO between two running cores: the pusher writes FIFO_WR and SEVs
/// every 13 ticks; the popper sleeps in WFE, wakes on the FIFO event / SEV,
/// drains FIFO_RD while FIFO_ST.VLD is set (storing the last word at
/// 0x2001_0000 and counting pops in r6), then sleeps again. Each push and
/// pop is MMIO, so the batch ends there; the popper's VLD also pends
/// SIO_IRQ_FIFO (disabled) on its NVIC until the drain. Both directions.
#[test]
fn fifo_push_wakes_wfe_and_drains() {
    // adds r1,#1; str r1,[r0,#0x54] (FIFO_WR); sev; nop x10; b <adds>
    let pusher: Vec<u16> = [0x3101u16, 0x6541, 0xBF40]
        .into_iter()
        .chain([0xBF00; 10])
        .chain([0xE7F1])
        .collect();
    // 0: wfe
    // 1: ldr r2,[r0,#0x50] (FIFO_ST); lsrs r2,r2,#1; bcc <wfe> (VLD clear)
    // 4: ldr r3,[r0,#0x58] (FIFO_RD); str r3,[r5]; adds r6,#1; b <ldr FIFO_ST>
    let popper = [
        0xBF20u16, 0x6D02, 0x0852, 0xD3FB, 0x6D83, 0x602B, 0x3601, 0xE7F8,
    ];
    for core0_pushes in [true, false] {
        eprintln!("core0 pushes: {core0_pushes}");
        let make = || {
            let (c0, c1) = if core0_pushes {
                (&pusher[..], &popper[..])
            } else {
                (&popper[..], &pusher[..])
            };
            dual(c0, c1, |s| {
                light_sleep(s);
                for core in 0..2 {
                    cpu(s, core).reg.r[0] = 0xD000_0000;
                    cpu(s, core).reg.r[5] = 0x2001_0000;
                }
            })
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.fused_dual_ticks() > 0);
        let pops = reg(&mut probe, core0_pushes as usize, 6);
        assert!(pops > 200, "popper drained {pops} words");
        assert_eq!(
            probe.bus.sram().read32(0x2001_0000),
            Some(pops),
            "every pushed word popped in order"
        );
        assert!(
            probe.batched_ticks() >= 1_500,
            "batched between FIFO accesses: {}",
            probe.batched_ticks()
        );
        check(make, 100);
    }
}

/// Core 0 sleeps in WFI, core 1 in WFE. TIMER0 alarms 0 / 1 wake core 0
/// through its IRQ (core 1 has the lines pending but disabled, which must
/// not refuse windows); the handler acknowledges INTR, counts at
/// 0x2001_0000 and SEVs core 1, which counts at 0x2001_0004 and sleeps
/// again. With `both_irq`, core 1 also enables the IRQs and takes them,
/// counting at 0x2001_0008.
fn dual_sleep(both_irq: bool) -> Rp2350System {
    // core1: wfe; ldr r0,[r5]; adds r0,#1; str r0,[r5]; b <wfe>
    let core1 = [0xBF20u16, 0x6828, 0x3001, 0x6028, 0xE7FA];
    // core0: wfi; b <wfi>
    let mut sys = dual(&[0xBF30, 0xE7FD], &core1, |s| {
        cpu(s, 1).reg.r[5] = 0x2001_0004;
        for core in 0..2 {
            let c = cpu(s, core);
            c.reg.r[1] = 0x3;
            c.reg.r[2] = 0x400B_003C; // TIMER0 INTR (W1C)
            c.reg.r[3] = 0x2001_0000 + 8 * core as u32;
        }
        s.nvic0.write_reg(0x100, 0x3);
        if both_irq {
            s.nvic1.write_reg(0x100, 0x3);
        }
    });
    // Handler: str r1,[r2]; ldr r0,[r3]; adds r0,#1; str r0,[r3]; sev; bx lr
    load(
        &[0x6011, 0x6818, 0x3001, 0x6018, 0xBF40, 0x4770],
        0x2000_0200,
        &mut sys,
    );
    vector(&mut sys, 16, 0x2000_0200);
    vector(&mut sys, 17, 0x2000_0200);
    sys.periph.timer0.write(Tick(0), 0x40, 0x3); // INTE
    sys.periph.timer0.write(Tick(0), 0x10, 3); // ALARM0 @ 3 us
    sys.periph.timer0.write(Tick(0), 0x14, 70); // ALARM1 @ 70 us
    sys
}

#[test]
fn both_cores_sleep_woken_by_irq_and_sev() {
    for both_irq in [false, true] {
        eprintln!("both_irq: {both_irq}");
        let mut probe = dual_sleep(both_irq);
        probe.run_until(Tick(20_000));
        let sram = probe.bus.sram();
        assert_eq!(sram.read32(0x2001_0000), Some(2), "core0 took both alarms");
        assert!(sram.read32(0x2001_0004).unwrap() >= 2, "core1 woken by SEV");
        if both_irq {
            assert_eq!(sram.read32(0x2001_0008), Some(2), "core1 took both");
        } else {
            assert_ne!(probe.nvic1.pending_word(0) & 0x3, 0, "core1 line latched");
        }
        assert!(
            probe.batched_ticks() >= 19_000,
            "both-asleep ticks batched: {}",
            probe.batched_ticks()
        );
        check(|| dual_sleep(both_irq), 600);
    }
}

/// Core 1's SysTick (RVR = 999, processor clock) pends SysTick every 1000
/// ticks; core 1's handler counts in r5. The window must stop before core
/// 1's next SysTick fire, not only core 0's: with both cores counting, and
/// with both asleep in WFI (the whole-window jump, which core 1's SysTick
/// wakes).
#[test]
fn core1_systick_bounds_the_window() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    // wfi; b <wfi>
    const WFI_LOOP: [u16; 2] = [0xBF30, 0xE7FD];
    for asleep in [false, true] {
        eprintln!("asleep: {asleep}");
        let code: &[u16] = if asleep { &WFI_LOOP } else { &COUNTER };
        let make = || {
            let mut sys = dual(code, code, |s| {
                s.scs1.systick_write(SYST_RVR, 999, 0);
                s.scs1
                    .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
            });
            // SysTick handler: adds r5,#1; bx lr
            load(&[0x3501, 0x4770], 0x2000_0300, &mut sys);
            vector(&mut sys, 15, 0x2000_0300);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(10_000));
        assert!(probe.fused_dual_ticks() > 0);
        let fired = reg(&mut probe, 1, 5);
        assert!(
            (9..=10).contains(&fired),
            "core1 SysTick fired {fired} times"
        );
        assert_eq!(reg(&mut probe, 0, 5), 0, "core0 has no SysTick");
        assert!(probe.batched_ticks() >= 9_000, "batched");
        check(make, 1_100);
    }
}

/// Window preconditions that involve core 1, poked from the host between
/// `run_until` calls.
#[test]
fn core1_window_preconditions() {
    let base = || {
        let mut sys = dual(&COUNTER, &COUNTER, |_| {});
        // IRQ 5 / PendSV handler: adds r5,#1; bx lr
        load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
        vector(&mut sys, 16 + 5, 0x2000_0200);
        vector(&mut sys, 14, 0x2000_0200);
        settled(sys)
    };

    // Enabled pending IRQ on core 1: taken on the next settle.
    let enabled_pending = move || {
        let mut sys = base();
        sys.nvic1.write_reg(0x100, 1 << 5);
        sys.nvic1.set_pending(5);
        sys
    };
    let mut probe = enabled_pending();
    probe.run_until(Tick(50));
    assert_eq!(reg(&mut probe, 1, 5), 1, "core1 took IRQ 5");
    check(enabled_pending, 100);

    // Pended PendSV on core 1.
    let pendsv = move || {
        let mut sys = base();
        sys.scs1.set_pendsv(true);
        sys
    };
    let mut probe = pendsv();
    probe.run_until(Tick(50));
    assert_eq!(reg(&mut probe, 1, 5), 1, "core1 took PendSV");
    check(pendsv, 100);

    // Disabled pending bits are inert once their edges settle.
    let disabled_pending = move || {
        let mut sys = base();
        sys.nvic0.set_pending(5);
        sys.nvic1.set_pending(6);
        sys
    };
    let mut probe = disabled_pending();
    probe.run_until(Tick(3_000));
    assert!(probe.fused_dual_ticks() > 0);
    assert!(probe.batched_ticks() >= 2_900, "disabled pending batched");
    assert!(probe.nvic0.is_pending(5) && probe.nvic1.is_pending(6));
    check(disabled_pending, 100);

    // SIO_IRQ_FIFO cases. The pending level converges again on the settle
    // of the last tick of each `run_until`, so the affected core observes
    // it mid-batch: every 13 ticks it reads its own NVIC_ISPR0 and stores
    // it at 0x2001_0000 + 4 * core.
    // nop x10; ldr r1,[r2]; str r1,[r3]; b <first nop>
    let observer: Vec<u16> = [0xBF00u16; 10]
        .into_iter()
        .chain([0x6811, 0x6019, 0xE7F2])
        .collect();
    let fifo_irq = mimop_rp2350::sio::SIO_IRQ_FIFO;
    for core in 0..2 {
        let observed = |poke: &dyn Fn(&mut Rp2350System)| {
            let (c0, c1) = if core == 0 {
                (&observer[..], &COUNTER[..])
            } else {
                (&COUNTER[..], &observer[..])
            };
            let mut sys = settled(dual(c0, c1, |s| {
                cpu(s, core).reg.r[2] = 0xE000_E200; // NVIC_ISPR0
                cpu(s, core).reg.r[3] = 0x2001_0000 + 4 * core as u32;
            }));
            poke(&mut sys);
            sys
        };
        // A disabled SIO_IRQ_FIFO pending bit with an empty RX FIFO is
        // *not* inert: the settle phase clears it (level-sensitive VLD).
        let stale_fifo_pend = || observed(&|s| nvic(s, core).set_pending(fifo_irq));
        check(stale_fifo_pend, 100);
        // Data in the core's RX FIFO (host push, no MMIO): the settle
        // phase pends SIO_IRQ_FIFO on that core every tick.
        let rx = || observed(&|s| s.periph.sio.fifo.push_rx(core as u32, 0x1234));
        let mut probe = rx();
        probe.run_until(Tick(40));
        assert!(nvic(&mut probe, core).is_pending(fifo_irq));
        assert_eq!(
            probe.bus.sram().read32(0x2001_0000 + 4 * core as u32),
            Some(1 << fifo_irq),
            "core{core} saw its SIO_IRQ_FIFO pending"
        );
        check(rx, 100);
    }
}

/// An MMIO write by either core ends the batch on that tick, which still
/// runs core 1 (after a core 0 break) and the full settle phase.
///
/// - GPIO: the writer toggles GPIO0 through SIO GPIO_OUT_XOR (FUNCSEL =
///   SIO, OE set), so the resolved pad state changes on that very tick.
/// - NVIC: the writer pends its own enabled IRQ 5 through NVIC_ISPR0, so
///   the settle of that tick takes it. The handler logs the writer's loop
///   counter r4 at each entry (array at r7), which would differ if the
///   entry slipped to the end of the batch.
#[test]
fn mmio_write_by_either_core_ends_batch() {
    // str r1,[r0]; adds r4,#1 x6; b <str>
    let writer: Vec<u16> = [0x6001u16]
        .into_iter()
        .chain([0x3401; 6])
        .chain([0xE7F7])
        .collect();
    for (what, target, value) in [
        ("gpio", 0xD000_0028u32, 1u32), // SIO GPIO_OUT_XOR
        ("nvic", 0xE000_E200, 1 << 5),  // NVIC_ISPR0
    ] {
        for core0_writes in [true, false] {
            eprintln!("{what}: core0 writes: {core0_writes}");
            let writer_core = (!core0_writes) as usize;
            let make = || {
                let (c0, c1) = if core0_writes {
                    (&writer[..], &COUNTER[..])
                } else {
                    (&COUNTER[..], &writer[..])
                };
                let mut sys = dual(c0, c1, |s| {
                    let w = cpu(s, writer_core);
                    w.reg.r[0] = target;
                    w.reg.r[1] = value;
                    w.reg.r[7] = 0x2001_0000;
                    route_pad(&mut s.periph, 0, 5); // GPIO0 FUNCSEL = SIO
                    s.periph.sio.write(0, 0x038, 1); // GPIO_OE_SET
                    nvic(s, writer_core).write_reg(0x100, 1 << 5);
                });
                // IRQ 5 handler: str r4,[r7]; adds r7,#4; bx lr
                load(&[0x603C, 0x3704, 0x4770], 0x2000_0200, &mut sys);
                vector(&mut sys, 16 + 5, 0x2000_0200);
                settled(sys)
            };
            let mut probe = make();
            probe.run_until(Tick(3_000));
            assert!(probe.fused_dual_ticks() > 0);
            assert!(probe.batched_ticks() >= 2_000, "batched between writes");
            if what == "nvic" {
                let entries = (reg(&mut probe, writer_core, 7) - 0x2001_0000) / 4;
                assert!(entries > 100, "IRQ 5 taken {entries} times");
            }
            check(make, 100);
        }
    }
}

/// A fault on either core (UDF -> HardFault) inside a batch, with the
/// other core running, settles its tick; the HardFault handler parks.
#[test]
fn fault_inside_batch_on_either_core() {
    // nop x20; udf #0
    let faulting: Vec<u16> = [0xBF00u16; 20].into_iter().chain([0xDE00]).collect();
    for core in 0..2 {
        eprintln!("core{core} faults");
        let make = || {
            let mut sys = if core == 0 {
                dual(&faulting, &COUNTER, |_| {})
            } else {
                dual(&COUNTER, &faulting, |_| {})
            };
            load(&[0xE7FE], 0x2000_0300, &mut sys);
            vector(&mut sys, 3, 0x2000_0300);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(200));
        assert!(!probe.is_halted());
        assert_eq!(cpu(&mut probe, core).reg.pc(), 0x2000_0300, "in HardFault");
        check(make, 100);
    }
}

/// Like [`dual`] with core 1 left in reset: core 0 alone runs `core0`.
fn single(core0: &[u16], setup: impl Fn(&mut Rp2350System)) -> Rp2350System {
    let mut sys = Rp2350System::new();
    load(core0, 0x2000_0000, &mut sys);
    let c0 = cpu(&mut sys, 0);
    c0.reg.set_pc(0x2000_0000);
    c0.reg.set_sp_main(0x2004_0000);
    sys.scs0.write(0xD08, 0x2000_1000);
    setup(&mut sys);
    sys
}

// A long ALU prefix ensures each boundary below is reached from a fused window.
fn fused_prefix(mut tail: Vec<u16>) -> Vec<u16> {
    let mut code = vec![0x3401; 12]; // adds r4, #1
    code.append(&mut tail);
    code
}

fn fault_handler(sys: &mut Rp2350System, number: u32) {
    load(&[0xe7fe], 0x2000_0200, sys);
    vector(sys, number, 0x2000_0200);
}

#[test]
fn fused_exit_instructions_and_mmio() {
    for (name, tail, address) in [
        ("wfe", vec![0xbf20, 0xe7fe], 0),
        ("wfi", vec![0xbf30, 0xe7fe], 0),
        ("sev", vec![0xbf40, 0xe7fe], 0),
        ("wfe.w", vec![0xf3af, 0x8002, 0xe7fe], 0),
        ("wfi.w", vec![0xf3af, 0x8003, 0xe7fe], 0),
        ("sev.w", vec![0xf3af, 0x8004, 0xe7fe], 0),
        ("svc", vec![0xdf00, 0xe7fe], 0),
        ("mmio", vec![0x6809, 0xe7fe], 0xe000_ed04), // ldr r1,[r1] (ICSR)
        ("basepri", vec![0xf381, 0x8811, 0x6812, 0xe7fe], 0xe000_ed04),
        ("faultmask", vec![0xb671, 0x680a, 0xe7fe], 0xe000_ed04),
    ] {
        let make = || {
            let mut sys = single(&fused_prefix(tail.clone()), |s| {
                cpu(s, 0).reg.r[1] = address;
                if name == "basepri" {
                    cpu(s, 0).reg.r[1] = 0x40;
                    cpu(s, 0).reg.r[2] = address;
                }
            });
            if name == "svc" {
                fault_handler(&mut sys, 11);
            }
            sys
        };
        check(make, 35);
        let mut probe = make();
        probe.run_until(Tick(35));
        assert!(probe.fused_ticks() >= 12, "{name}");
    }
}

/// UDIV / SDIV by zero read CCR.DIV_0_TRP without ending a quiet batch.
#[test]
fn fused_divide_by_zero_reads_ccr() {
    for tail in [
        vec![0xfbb1, 0xf2f0, 0xe7fe], // udiv r2, r1, r0
        vec![0xfb91, 0xf2f0, 0xe7fe], // sdiv r2, r1, r0
    ] {
        for trap in [false, true] {
            let make = || {
                let mut sys = single(&fused_prefix(tail.clone()), |s| {
                    cpu(s, 0).reg.r[0] = 0;
                    cpu(s, 0).reg.r[1] = 7;
                    if trap {
                        s.scs0.write(0xd14, 1 << 4);
                    }
                });
                fault_handler(&mut sys, 6);
                sys
            };
            check(make, 32);
            let mut probe = make();
            probe.run_until(Tick(32));
            assert!(
                probe.fused_ticks() >= if trap { 12 } else { 30 },
                "trap={trap}"
            );
            assert!(probe.batch_exits() <= 2, "trap={trap}");
            if !trap {
                assert_eq!(reg(&mut probe, 0, 2), 0);
            }
        }
    }
}

#[test]
fn fused_vfp_sysreg_reads_and_it_skip() {
    for cpacr in [0, 0x0050_0000, 0x00f0_0000] {
        for unprivileged in [false, true] {
            for skipped in [false, true] {
                let make = || {
                    let tail = if skipped {
                        vec![0x2801, 0xbf08, 0xee00, 0x0a10, 0xe7fe]
                    } else {
                        vec![0xee00, 0x0a10, 0xe7fe]
                    };
                    let mut sys = single(&fused_prefix(tail), |s| {
                        s.scs0.write(0xd88, cpacr);
                        s.scs0.write(0xd24, 1 << 18); // enable UsageFault delivery
                        s.scs0.write(0xf3c, 0x0240_0000);
                        cpu(s, 0).reg.r[0] = 0x3f80_0000;
                        if unprivileged {
                            cpu(s, 0).set_control_bits(1);
                        }
                    });
                    fault_handler(&mut sys, 6);
                    sys
                };
                check(make, 35);
                let mut probe = make();
                probe.run_until(Tick(35));
                assert!(
                    probe.fused_ticks() >= 12,
                    "cpacr={cpacr:#x} unprivileged={unprivileged} skipped={skipped}"
                );
                if cpacr == 0x00f0_0000 || (cpacr == 0x0050_0000 && !unprivileged) || skipped {
                    assert!(probe.fused_ticks() >= 30);
                }
                if cpacr == 0x00f0_0000 && !skipped {
                    assert_eq!(cpu(&mut probe, 0).control() & 4, 4);
                    assert_eq!(cpu(&mut probe, 0).reg.fpscr, 0x0240_0000);
                } else if !skipped && (cpacr == 0 || (cpacr == 0x0050_0000 && unprivileged)) {
                    assert_eq!(cpu(&mut probe, 0).reg.exception_number, 6);
                }
            }
        }
    }
}

#[test]
fn fused_unaligned_ldr_reads_ccr() {
    for trap in [false, true] {
        let make = || {
            let mut sys = single(&fused_prefix(vec![0x6808, 0xe7fe]), |s| {
                cpu(s, 0).reg.r[1] = 0x2000_0101;
                if trap {
                    s.scs0.write(0xd14, 1 << 3);
                }
            });
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            fault_handler(&mut sys, 6);
            sys
        };
        check(make, 32);
        let mut probe = make();
        probe.run_until(Tick(32));
        assert!(probe.fused_ticks() >= if trap { 12 } else { 30 });
    }
}

#[test]
fn fused_lazy_fp_save_and_fault() {
    for valid_area in [true, false] {
        let make = || {
            let mut sys = single(&fused_prefix(vec![0xeeb0, 0x0a60, 0xe7fe]), |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                s.scs0.activate_lazy_fp(
                    if valid_area { 0x2003_0000 } else { 0x3000_0000 },
                    mimop_rp2350::scs::fpccr::HFRDY,
                );
                cpu(s, 0).reg.s[1] = 0x3f80_0000;
            });
            fault_handler(&mut sys, 3);
            sys
        };
        check(make, 32);
        let mut probe = make();
        probe.run_until(Tick(32));
        assert!(probe.fused_ticks() >= 12);
        if valid_area {
            assert_eq!(probe.scs0.fpccr() & mimop_rp2350::scs::fpccr::LSPACT, 0);
        }
    }
}

#[test]
fn dual_core_vfp_and_divide_sysregs() {
    // VMOV S0,R0; UDIV R2,R1,R0; ADDS R4,#1; B back to VMOV.
    // E7F9 branches from halfword 5 to halfword 0 (PC-relative -14 bytes).
    let code = [0xee00, 0x0a10, 0xfbb1, 0xf2f0, 0x3401, 0xe7f9];
    for cpacr_cores in [1u8, 2, 3] {
        for trap_cores in [0u8, 1, 2, 3] {
            let make = || {
                let mut sys = dual(&code, &code, |s| {
                    for core in 0..2 {
                        cpu(s, core).reg.r[0] = 0;
                        cpu(s, core).reg.r[1] = 7;
                        let scs = if core == 0 { &mut s.scs0 } else { &mut s.scs1 };
                        if cpacr_cores & (1 << core) != 0 {
                            scs.write(0xd88, 0x00f0_0000);
                            scs.write(0xf3c, 0x0240_0000);
                        }
                        if trap_cores & (1 << core) != 0 {
                            scs.write(0xd14, 1 << 4);
                        }
                        scs.write(0xd24, 1 << 18);
                    }
                });
                fault_handler(&mut sys, 6);
                sys
            };
            check(make, 200);
            let mut probe = make();
            probe.run_until(Tick(200));
            assert!(
                probe.fused_dual_ticks() > 0,
                "cpacr={cpacr_cores} trap={trap_cores}"
            );
            for core in 0..2 {
                let enabled = cpacr_cores & (1 << core) != 0;
                let trapped = trap_cores & (1 << core) != 0;
                if !enabled || trapped {
                    assert_eq!(cpu(&mut probe, core).reg.exception_number, 6);
                } else {
                    assert_eq!(cpu(&mut probe, core).reg.r[2], 0);
                    assert!(cpu(&mut probe, core).reg.r[4] > 0);
                    assert_eq!(cpu(&mut probe, core).reg.fpscr, 0x0240_0000);
                }
            }
        }
    }
}

#[test]
fn fused_systick_lazy_fp_exception() {
    use mimop_rp2350::scs::fpccr;
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    // VMOV S0,R0; ADDS R4,#1; B back to VMOV (E7FB = -10 bytes).
    for lazy in [false, true] {
        let make = || {
            let mut sys = single(&[0xee00, 0x0a10, 0x3401, 0xe7fb], |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                s.scs0
                    .write(0xf34, fpccr::ASPEN | if lazy { fpccr::LSPEN } else { 0 });
                s.scs0.systick_write(SYST_RVR, 37, 0);
                s.scs0
                    .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
                cpu(s, 0).reg.r[0] = 0x3f80_0000;
                cpu(s, 0).reg.s[1] = 0x4000_0000;
            });
            // VMOV.F32 S0,S1; BX LR.
            load(&[0xeeb0, 0x0a60, 0x4770], 0x2000_0200, &mut sys);
            vector(&mut sys, 15, 0x2000_0200);
            sys
        };
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(300));
        assert!(probe.fused_ticks() > 100, "lazy={lazy}");
        assert_eq!(probe.scs0.fpccr() & fpccr::LSPACT, 0);
    }
}

#[test]
fn fused_scs_store_changes_next_instruction() {
    // STR R3,[R1] (600B), followed by a dependent VMOV or UDIV.
    for case in 0..3 {
        let make = || {
            let tail = if case == 1 {
                vec![0x600b, 0xfbb1, 0xf2f0, 0xe7fe] // UDIV R2,R1,R0
            } else {
                vec![0x600b, 0xee00, 0x0a10, 0xe7fe] // VMOV S0,R0
            };
            let mut sys = single(&fused_prefix(tail), |s| {
                let c = cpu(s, 0);
                c.reg.r[0] = 0;
                c.reg.r[1] = if case == 1 { 0xe000_ed14 } else { 0xe000_ed88 };
                c.reg.r[3] = match case {
                    0 => 0x00f0_0000,
                    1 => 1 << 4,
                    _ => 0,
                };
                if case == 2 {
                    s.scs0.write(0xd88, 0x00f0_0000);
                }
                s.scs0.write(0xd24, 1 << 18);
            });
            fault_handler(&mut sys, 6);
            sys
        };
        check(make, 40);
        let mut probe = make();
        probe.run_until(Tick(40));
        assert!(probe.fused_ticks() >= 12, "case={case}");
        if case == 0 {
            assert_eq!(cpu(&mut probe, 0).reg.exception_number, 0);
        } else {
            assert_eq!(cpu(&mut probe, 0).reg.exception_number, 6);
        }
    }
}

#[test]
fn quiet_instruction_fetched_from_mmio() {
    use mimop_rp2350::mpu::{ctrl, reg};
    let make = || {
        single(&fused_prefix(vec![0x4700]), |sys| {
            // BX to SIO CPUID. Its low halfword on core 0 decodes as LSLS r0,r0,#0.
            cpu(sys, 0).r[0] = 0xd000_0001;
            sys.mpu0.write(reg::MAIR0, 0x44);
            sys.mpu0.write(reg::RBAR, 2);
            sys.mpu0.write(reg::RLAR, 0xdfff_ffe1);
            sys.mpu0.write(reg::CTRL, ctrl::ENABLE);
        })
    };
    compare_every_tick_n(make, 16);
    let mut probe = make();
    probe.run_until(Tick(14));
    assert_eq!(cpu(&mut probe, 0).pc(), 0xd000_0002);
    assert!(probe.fused_ticks() > 0);
}

#[test]
fn fused_mpu_unprivileged_sysreg_reads() {
    for vfp in [false, true] {
        let make = || {
            let tail = if vfp {
                vec![0xee00, 0x0a10, 0xe7fe]
            } else {
                vec![0xfbb1, 0xf2f0, 0xe7fe]
            };
            let mut sys = single(&fused_prefix(tail), |s| {
                use mimop_rp2350::mpu::reg;
                s.mpu0.write(reg::MAIR0, 0x44);
                s.mpu0.write(reg::RBAR, 0x2000_0006);
                s.mpu0.write(reg::RLAR, 0x2000_03e1);
                s.mpu0.write(reg::CTRL, mimop_rp2350::mpu::ctrl::ENABLE);
                s.scs0.write(0xd88, 0x00f0_0000);
                cpu(s, 0).set_control_bits(1);
                cpu(s, 0).reg.r[0] = 0;
                cpu(s, 0).reg.r[1] = 7;
            });
            fault_handler(&mut sys, 4);
            fault_handler(&mut sys, 6);
            sys
        };
        check(make, 32);
        let mut probe = make();
        probe.run_until(Tick(32));
        assert!(probe.fused_ticks() >= 30);
        if vfp {
            assert_eq!(cpu(&mut probe, 0).control() & 5, 5);
        } else {
            assert_eq!(reg(&mut probe, 0, 2), 0);
        }
    }
}

#[test]
fn fp_loop_elf_stays_fused() {
    let Some(elf) =
        mimop_testkit::firmware::build_m33_c_hardfp(env!("CARGO_MANIFEST_DIR"), "fp_loop")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "fp_loop: hard-float toolchain unavailable",
        );
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys
    };
    check(make, 2_000);
    let mut probe = make();
    probe.run_until(Tick(20_000));
    assert!(probe.fused_ticks() > 18_000);
    assert!(probe.block_ticks() > 10_000, "{}", probe.block_ticks());
}

#[test]
fn multiword_loop_elf_stays_fused() {
    let Some(elf) =
        mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "multiword_loop")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "multiword_loop: M33 toolchain unavailable",
        );
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys
    };
    check(make, 2_000);
    let mut probe = make();
    probe.run_until(Tick(20_000));
    assert!(probe.fused_ticks() > 18_000);
    assert!(probe.block_ticks() > 0);
}

#[test]
fn fused_multiword_faults_match_step_one() {
    for case in [
        "push_stkof",
        "push_stkof_ignored",
        "pop_invstate",
        "ldm_mid_unmapped",
    ] {
        let make = || {
            let tail = match case {
                "push_stkof" | "push_stkof_ignored" => vec![0xb510, 0xe7fe],
                "pop_invstate" => vec![0xbd10, 0xe7fe],
                _ => vec![0xc938, 0xe7fe], // LDMIA R1!, {R3-R5}
            };
            let mut sys = single(&fused_prefix(tail), |s| {
                let state = cpu(s, 0);
                match case {
                    "push_stkof" | "push_stkof_ignored" => {
                        state.reg.set_sp_main(0x2004_0000);
                        state.msplim = 0x2004_0000;
                        if case == "push_stkof_ignored" {
                            state.faultmask = true;
                        }
                    }
                    "pop_invstate" => {
                        state.reg.set_sp_main(0x2000_0400);
                    }
                    _ => {
                        state.reg.r[1] = 0x2008_1ff8;
                    }
                }
            });
            if case == "push_stkof_ignored" {
                sys.scs0.write(0xd14, 1 << 10); // CCR.STKOFHFNMIGN
            }
            if case == "pop_invstate" {
                sys.bus.sram_mut().load(0x2000_0400, &[0; 8]);
            }
            if case == "ldm_mid_unmapped" {
                sys.bus.sram_mut().load(0x2008_1ff8, &[0x5a; 8]);
            }
            sys.scs0.write(0xd24, (1 << 17) | (1 << 18));
            fault_handler(&mut sys, if case == "ldm_mid_unmapped" { 5 } else { 6 });
            sys
        };
        check(make, 35);
        let mut probe = make();
        probe.run_until(Tick(35));
        assert!(probe.fused_ticks() >= 12, "{case}");
    }
}

#[test]
fn fused_multiword_mpu_boundary() {
    use mimop_rp2350::mpu::{ctrl, reg as mr};
    use mimop_rp2350::scs::cfsr;
    // The first word is in region 1; the second is in region 2.
    for (name, code, base, denied) in [
        ("ldm", vec![0xc930], 0x2001_001c, true),
        ("stm", vec![0xc130], 0x2001_001c, true),
        ("push", vec![0xb430], 0x2001_0024, true),
        ("pop", vec![0xbc30], 0x2001_001c, true),
        ("ldm_permitted", vec![0xc930], 0x2001_001c, false),
        ("stm_permitted", vec![0xc130], 0x2001_001c, false),
        ("ldm_w", vec![0xe8b1, 0x0030], 0x2001_001c, true),
        ("stm_w", vec![0xe8a1, 0x0030], 0x2001_001c, true),
        ("ldmdb", vec![0xe931, 0x0030], 0x2001_0024, true),
        ("stmdb", vec![0xe921, 0x0030], 0x2001_0024, true),
    ] {
        let make = || {
            let mut tail = code.clone();
            tail.push(0xe7fe);
            let mut s = single(&fused_prefix(tail), |s| {
                let c = cpu(s, 0);
                c.set_control_bits(1);
                c.reg.r[1] = base;
                c.reg.r[4] = 0x1111_1111;
                c.reg.r[5] = 0x2222_2222;
                if matches!(name, "push" | "pop") {
                    c.reg.set_sp_main(base);
                }
                s.scs0.write(0xd24, 1 << 16);
                s.mpu0.write(mr::MAIR0, 0x44);
                s.mpu0.write(mr::RNR, 0);
                s.mpu0.write(mr::RBAR, 0x2000_0006);
                s.mpu0.write(mr::RLAR, 0x2000_03e1);
                s.mpu0.write(mr::RNR, 1);
                s.mpu0.write(mr::RBAR, 0x2001_0002);
                s.mpu0.write(mr::RLAR, 0x2001_0001);
                s.mpu0.write(mr::RNR, 2);
                s.mpu0
                    .write(mr::RBAR, if denied { 0x2001_0020 } else { 0x2001_0022 });
                s.mpu0.write(mr::RLAR, 0x2001_0021);
                s.mpu0.write(mr::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
            });
            s.bus
                .sram_mut()
                .load(0x2001_001c, &0xaaaa_aaaa_u32.to_le_bytes());
            s.bus
                .sram_mut()
                .load(0x2001_0020, &0xbbbb_bbbb_u32.to_le_bytes());
            fault_handler(&mut s, 4);
            s
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(30));
        assert!(s.fused_ticks() >= 12, "{name}");
        if denied {
            assert_eq!(cpu(&mut s, 0).reg.exception_number, 4, "{name}");
            assert_eq!(
                s.scs0.mmfar(),
                0x2001_0020,
                "{name} cfsr={:#x} hfsr={:#x}",
                s.scs0.cfsr(),
                s.scs0.hfsr()
            );
            assert_ne!(s.scs0.cfsr() & cfsr::MMARVALID, 0, "{name}");
            assert_ne!(s.scs0.cfsr() & cfsr::DACCVIOL, 0, "{name}");
            assert_eq!(reg(&mut s, 0, 4), 0x1111_111d, "{name}");
            assert_eq!(reg(&mut s, 0, 5), 0x2222_2222, "{name}");
            if !matches!(name, "push" | "pop") {
                assert_eq!(reg(&mut s, 0, 1), base, "{name}");
            }
            if matches!(name, "push" | "pop") {
                // Exception entry stacks eight words on the original MSP.
                assert_eq!(cpu(&mut s, 0).reg.sp_main(), (base & !7) - 32, "{name}");
            }
            if matches!(name, "stm" | "stm_w" | "stmdb") {
                assert_eq!(
                    s.bus.sram().read32(0x2001_001c).unwrap(),
                    0xaaaa_aaaa,
                    "{name}"
                );
            }
        } else {
            assert_eq!(cpu(&mut s, 0).reg.exception_number, 0, "{name}");
            assert_eq!(reg(&mut s, 0, 1), base + 8, "{name}");
            if name == "ldm_permitted" {
                assert_eq!(reg(&mut s, 0, 4), 0xaaaa_aaaa);
                assert_eq!(reg(&mut s, 0, 5), 0xbbbb_bbbb);
            } else {
                assert_eq!(s.bus.sram().read32(base).unwrap(), 0x1111_111d);
                assert_eq!(s.bus.sram().read32(base + 4).unwrap(), 0x2222_2222);
            }
        }
    }
}

#[test]
fn fused_multiword_unaligned_sp_matches_step_one() {
    use mimop_rp2350::scs::cfsr;
    for code in [vec![0xb430, 0xe7fe], vec![0xbc30, 0xe7fe]] {
        let make = || {
            let mut s = single(&fused_prefix(code.clone()), |s| {
                cpu(s, 0).reg.set_sp_main(0x2000_0802);
                s.scs0.write(0xd24, 1 << 18);
            });
            fault_handler(&mut s, 6);
            s
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(30));
        assert!(s.fused_ticks() >= 12);
        assert_ne!(s.scs0.cfsr() & cfsr::UNALIGNED, 0);
    }
}

#[test]
fn fused_stm_mpu_registers_change_next_fetch() {
    use mimop_rp2350::mpu::{ctrl, reg as mr};
    use mimop_rp2350::scs::cfsr;
    let make = || {
        let mut s = single(&fused_prefix(vec![0xc130, 0x3401, 0xe7fe]), |s| {
            let c = cpu(s, 0);
            c.reg.r[1] = 0xe000_ed98; // RNR, then RBAR
            c.reg.r[4] = 0xffff_fff4; // prefix increments this to region 0
            c.reg.r[5] = 0x2000_0007; // mark it XN
            s.mpu0.write(mr::MAIR0, 0x44);
            s.mpu0.write(mr::RNR, 0);
            s.mpu0.write(mr::RBAR, 0x2000_0006);
            s.mpu0.write(mr::RLAR, 0x2000_0001);
            s.mpu0.write(mr::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
            s.scs0.write(0xd24, 1 << 16);
        });
        fault_handler(&mut s, 4);
        s
    };
    check(make, 30);
    let mut s = make();
    s.run_until(Tick(30));
    assert!(s.fused_ticks() >= 12);
    assert_eq!(cpu(&mut s, 0).reg.exception_number, 4);
    assert_ne!(s.scs0.cfsr() & cfsr::IACCVIOL, 0);
    assert_eq!(s.mpu0.read(mr::RBAR), 0x2000_0007);
}

#[test]
fn fused_stm_sio_side_effect_and_sram_words() {
    let make = || {
        single(&fused_prefix(vec![0xc130, 0xc230, 0xe7fe]), |s| {
            let c = cpu(s, 0);
            c.reg.r[1] = 0x2000_0800;
            c.reg.r[2] = 0xd000_0014; // GPIO_HI_OUT, GPIO_OUT_SET
            c.reg.r[4] = 1;
            c.reg.r[5] = 2;
        })
    };
    check(make, 30);
    let mut s = make();
    s.run_until(Tick(30));
    assert!(s.fused_ticks() >= 12);
    assert_eq!(s.bus.sram().read32(0x2000_0800).unwrap(), 13); // prefix increments R4
    assert_eq!(s.bus.sram().read32(0x2000_0804).unwrap(), 2);
    assert_eq!(s.periph.sio.debug_read(0, 0x010), 2);
    assert_eq!(s.periph.sio.debug_read(0, 0x014), 13);
}

#[test]
fn fused_multiword_pc_exception_return() {
    // POP {r4,pc}; STMDB/LDMIA.W SP! {r4-r10,lr/pc}; and LDMIA.W with a
    // base other than SP (PUSH {r4,lr}; MOV r0,sp; ADD sp,#8;
    // LDMIA.W r0,{r4,pc}) all load EXC_RETURN in Handler mode.
    for (variant, handler) in [
        ("t16", vec![0xb510, 0xbd10]),
        ("wide", vec![0xe92d, 0x47f0, 0xe8bd, 0x87f0]),
        ("ldm_w_r0", vec![0xb510, 0x4668, 0xb002, 0xe890, 0x8010]),
    ] {
        let make = || {
            let mut s = single(&fused_prefix(vec![0xdf00, 0xe7fe]), |_| {});
            load(&handler, 0x2000_0200, &mut s);
            vector(&mut s, 11, 0x2000_0200);
            s
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(30));
        assert!(s.fused_ticks() >= 12);
        assert_eq!(cpu(&mut s, 0).reg.exception_number, 0, "{variant}");
    }
}

#[test]
fn fused_fp_ready_opens_and_reuses_context() {
    // Two VMOVs per trip. The first instruction opens FPCA with ASPEN set.
    let code = [0xee00, 0x0a10, 0xee00, 0x0a10, 0xe7fa];
    let make = || {
        single(&code, |s| {
            s.scs0.write(0xd88, 0x00f0_0000);
            cpu(s, 0).reg.r[0] = 0x3f80_0000;
        })
    };
    check(make, 40);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 80);
    assert_ne!(cpu(&mut probe, 0).control() & 4, 0);
}

#[test]
fn fused_secure_transfers_recheck_the_fp_context() {
    // VMOV S0,R0 / VLSTM R1 / VMOV S0,R2 / VLLDM R1 / repeat.
    let code = [
        0xee00, 0x0a10, 0xec21, 0x0a00, 0xee00, 0x2a10, 0xec31, 0x0a00, 0xe7f6,
    ];
    let make = || {
        single(&code, |s| {
            s.scs0.write(0xd88, 0x00f0_0000);
            cpu(s, 0).reg.r[0] = 0x3f800000;
            cpu(s, 0).reg.r[1] = 0x20030000;
        })
    };
    check(make, 40);
    let mut sys = make();
    sys.run_until(Tick(100));
    assert_eq!(sys.bus.sram().read32(0x20030000).unwrap(), 0x3f800000);
}

#[test]
fn fused_fp_ready_after_lazy_save() {
    let code = fused_prefix(vec![0xeeb0, 0x0a60, 0xeeb0, 0x0a60, 0xe7fa]);
    let make = || {
        single(&code, |s| {
            s.scs0.write(0xd88, 0x00f0_0000);
            s.scs0
                .activate_lazy_fp(0x2003_0000, mimop_rp2350::scs::fpccr::HFRDY);
            cpu(s, 0).reg.s[1] = 0x3f80_0000;
        })
    };
    check(make, 40);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 80);
    assert_eq!(probe.scs0.fpccr() & mimop_rp2350::scs::fpccr::LSPACT, 0);
}

#[test]
fn fused_it_fast_integer_branch_and_vfp() {
    // ITE EQ executes the first VMOV and skips the second, or vice versa.
    let vfp = [0xbf0c, 0xee00, 0x0a10, 0xee00, 0x0a10, 0xe7fe];
    // The same IT block holds an integer FAST instruction and a branch.
    let integer = [0xbf0c, 0x3401, 0xd1fe, 0xe7fe];
    for z in [false, true] {
        for code in [&vfp[..], &integer[..]] {
            let make = || {
                single(code, |s| {
                    s.scs0.write(0xd88, 0x00f0_0000);
                    cpu(s, 0).reg.apsr.z = z;
                    cpu(s, 0).reg.r[0] = 0x3f80_0000;
                })
            };
            check(make, 16);
            let mut probe = make();
            probe.run_until(Tick(40));
            assert!(probe.fused_ticks() > 0);
        }
    }
}

#[test]
fn fused_cpacr_write_closes_fp_ready_loop() {
    // VMOV opens the fact; STR disables CP10 through SCS MMIO; VMOV faults.
    let code = [0xee00, 0x0a10, 0x6008, 0xee00, 0x0a10, 0xe7fe];
    let make = || {
        let mut sys = single(&code, |s| {
            s.scs0.write(0xd88, 0x00f0_0000);
            s.scs0.write(0xd24, 1 << 18);
            cpu(s, 0).reg.r[0] = 0;
            cpu(s, 0).reg.r[1] = 0xe000_ed88;
        });
        fault_handler(&mut sys, 6);
        sys
    };
    check(make, 16);
    let mut probe = make();
    probe.run_until(Tick(30));
    assert_eq!(cpu(&mut probe, 0).reg.exception_number, 6);
}

#[test]
fn fused_it_integer_before_vfp_preserves_fp_gate() {
    for cpacr in [0, 0x00f0_0000] {
        for execute_vfp in [false, true] {
            // ITE EQ: ADDS makes zero in the then arm; VMOV is the else arm.
            let code = fused_prefix(vec![
                0x2a00, 0xbf0c, 0x3401, 0xee00, 0x0a10, 0xee00, 0x0a10, 0xe7fe,
            ]);
            let make = || {
                let mut s = single(&code, |s| {
                    s.scs0.write(0xd88, cpacr);
                    s.scs0.write(0xd24, 1 << 18);
                    cpu(s, 0).reg.r[0] = 0x3f80_0000;
                    cpu(s, 0).reg.r[2] = u32::from(execute_vfp);
                    cpu(s, 0).reg.r[4] = 0xffff_fff3;
                });
                fault_handler(&mut s, 6);
                s
            };
            check(make, 30);
            let mut s = make();
            s.run_until(Tick(30));
            assert!(s.fused_ticks() >= 12);
            assert_eq!(cpu(&mut s, 0).reg.exception_number == 6, cpacr == 0);
        }
    }
}

#[test]
fn fused_multiword_cpacr_store_closes_fp_ready_loop() {
    for push in [false, true] {
        // VMOV establishes fp_ready; STM or PUSH writes zero to CPACR.
        let tail = if push {
            vec![0xee00, 0x0a10, 0xb401, 0x4695, 0xee00, 0x0a10, 0xe7fe]
        } else {
            vec![0xee00, 0x0a10, 0xc101, 0xee00, 0x0a10, 0xe7fe]
        };
        let make = || {
            let mut s = single(&fused_prefix(tail.clone()), |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                s.scs0.write(0xd24, 1 << 18);
                let c = cpu(s, 0);
                c.reg.r[0] = 0;
                c.reg.r[1] = 0xe000_ed88;
                c.reg.r[2] = 0x2004_0000;
                if push {
                    c.set_control_bits(2); // use PSP for PUSH; restore it to SRAM before the fault
                    c.reg.set_sp_process(0xe000_ed8c);
                }
            });
            fault_handler(&mut s, 6);
            s
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(30));
        assert!(s.fused_ticks() >= 12);
        let cfsr = s.scs0.cfsr();
        let cpacr = s.scs0.read(0xd88);
        assert_eq!(
            cpu(&mut s, 0).reg.exception_number,
            6,
            "push={push} cfsr={cfsr:#x} cpacr={cpacr:#x}"
        );
    }
}

#[test]
fn fused_dual_both_cores_reuse_fp_ready() {
    let code = [0xee00, 0x0a10, 0xee00, 0x0a10, 0xe7fa];
    let make = || {
        dual(&code, &code, |s| {
            s.scs0.write(0xd88, 0x00f0_0000);
            s.scs1.write(0xd88, 0x00f0_0000);
            cpu(s, 0).reg.r[0] = 0x3f80_0000;
            cpu(s, 1).reg.r[0] = 0x4000_0000;
        })
    };
    check(make, 40);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_dual_ticks() > 80);
    assert_ne!(cpu(&mut probe, 0).control() & 4, 0);
    assert_ne!(cpu(&mut probe, 1).control() & 4, 0);
}

#[test]
fn fused_memory_and_exclusive_instructions() {
    for tail in [
        vec![0x6008, 0x680a, 0xe7fe],                 // str; ldr
        vec![0xe8d1, 0x0f4f, 0xe8c1, 0x020f, 0xe7fe], // ldrexb; strexb
        vec![0xe8d1, 0xf002, 0xe7fe],                 // tbb [r1,r2]
        vec![0xed91, 0x0a00, 0xe7fe],                 // vldr s0,[r1]
    ] {
        let make = || {
            let mut sys = single(&fused_prefix(tail.clone()), |s| {
                cpu(s, 0).reg.r[1] = 0x2000_0100;
                cpu(s, 0).reg.r[2] = 0;
            });
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            fault_handler(&mut sys, 6); // NOCP UsageFault
            sys
        };
        check(make, 32);
        let mut probe = make();
        probe.run_until(Tick(32));
        assert!(probe.fused_ticks() >= 12);
    }
}

#[test]
fn fused_mpu_control_write_changes_next_fetch() {
    use mimop_rp2350::mpu::ctrl;
    let make = || {
        let mut sys = single(&fused_prefix(vec![0x6008, 0xe7fe]), |s| {
            cpu(s, 0).reg.r[0] = ctrl::ENABLE;
            cpu(s, 0).reg.r[1] = 0xe000_ed94;
        });
        fault_handler(&mut sys, 4);
        sys
    };
    check(make, 30);
    let mut sys = make();
    sys.run_until(Tick(30));
    assert!(sys.fused_ticks() >= 12);
}

#[test]
fn fused_sp_limit_and_vfp_gate() {
    for (tail, setup) in [
        (vec![0xb081, 0xe7fe], 0u8),         // sub sp,#4 across MSPLIM
        (vec![0xee00, 0x0a10, 0xe7fe], 1u8), // vmov s0,r0 with NOCP
        (vec![0xee00, 0x0a10, 0xe7fe], 2u8), // enabled CPACR
    ] {
        let make = || {
            let mut sys = single(&fused_prefix(tail.clone()), |s| {
                if setup == 0 {
                    cpu(s, 0).msplim = 0x2004_0000;
                }
                if setup == 2 {
                    s.scs0.write(0xd88, 0x00f0_0000);
                }
            });
            fault_handler(&mut sys, 6);
            sys
        };
        check(make, 32);
        let mut probe = make();
        probe.run_until(Tick(32));
        assert!(probe.fused_ticks() >= 12);
    }
}

#[test]
fn fused_stack_limit_ignored_under_faultmask_reads_ccr() {
    let make = || {
        let mut code = fused_prefix(vec![0xb671]); // cpsid f exits the first fused window
        code.extend([0x3401; 12]); // re-enter, then run adds r4, #1
        code.extend([0xb081, 0xe7fe]); // sub sp, #4 across MSPLIM; b .
        single(&code, |s| {
            cpu(s, 0).msplim = 0x2004_0000;
            s.scs0.write(0xd14, 1 << 10); // CCR.STKOFHFNMIGN
        })
    };
    check(make, 35);
    let mut probe = make();
    probe.run_until(Tick(35));
    assert!(probe.fused_ticks() >= 12);
    assert!(cpu(&mut probe, 0).faultmask);
    assert_eq!(cpu(&mut probe, 0).reg.sp_main(), 0x2003_fffc);
}

#[test]
fn fused_faultmask_suppresses_new_mpu_without_hfnmiena() {
    use mimop_rp2350::mpu::ctrl;
    let make = || {
        let mut code = fused_prefix(vec![0xb671]); // cpsid f
        code.extend([0x3401; 12]);
        code.extend([0x6008, 0xe7fe]); // str MPU_CTRL; b .
        single(&code, |s| {
            cpu(s, 0).reg.r[0] = ctrl::ENABLE;
            cpu(s, 0).reg.r[1] = 0xe000_ed94;
        })
    };
    check(make, 45);
    let mut sys = make();
    sys.run_until(Tick(45));
    assert!(!sys.is_halted());
    assert!(sys.mpu0.enabled());
    assert!(sys.fused_ticks() >= 30);
}

#[test]
fn fused_mpu_region_write_changes_next_fetch() {
    use mimop_rp2350::mpu::{ctrl, reg};
    let make = || {
        let mut sys = single(&fused_prefix(vec![0x6008, 0xe7fe]), |s| {
            cpu(s, 0).reg.r[0] = 0x2000_0001; // XN for region 0
            cpu(s, 0).reg.r[1] = 0xe000_ed9c; // MPU_RBAR
        });
        fault_handler(&mut sys, 4);
        sys.mpu0.write(reg::MAIR0, 0x44);
        sys.mpu0.write(reg::RNR, 0);
        sys.mpu0.write(reg::RBAR, 0x2000_0006); // RO, executable
        sys.mpu0.write(reg::RLAR, 0x2000_03e1);
        sys.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
        sys
    };
    check(make, 30);
    let mut sys = make();
    sys.run_until(Tick(30));
    assert!(
        sys.fused_ticks() >= 12,
        "fused={} cfsr={:#x} halt={:?}",
        sys.fused_ticks(),
        sys.scs0.cfsr(),
        sys.halt_reason()
    );
    assert_ne!(sys.scs0.cfsr(), 0);
}

#[test]
fn fused_msr_control_drops_privilege_before_load() {
    use mimop_rp2350::mpu::{ctrl, reg};
    let make = || {
        let mut sys = single(&fused_prefix(vec![0xf382, 0x8814, 0x6808, 0xe7fe]), |s| {
            cpu(s, 0).reg.r[1] = 0x2002_0000;
            cpu(s, 0).reg.r[2] = 1; // CONTROL.nPRIV
        });
        fault_handler(&mut sys, 4);
        // Executable code; privileged-only data; stack remains accessible.
        sys.mpu0.write(reg::MAIR0, 0x44);
        sys.mpu0.write(reg::RNR, 0);
        sys.mpu0.write(reg::RBAR, 0x2000_0006);
        sys.mpu0.write(reg::RLAR, 0x2000_03e1);
        sys.mpu0.write(reg::RNR, 1);
        sys.mpu0.write(reg::RBAR, 0x2002_0000);
        sys.mpu0.write(reg::RLAR, 0x2002_03e1);
        sys.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
        sys
    };
    check(make, 32);
    let mut sys = make();
    sys.run_until(Tick(32));
    assert_ne!(sys.scs0.cfsr(), 0);
    assert!(sys.fused_ticks() >= 12);
}

#[test]
fn fused_faultmask_with_mpu_already_enabled() {
    use mimop_rp2350::mpu::{ctrl, reg};
    let make = || {
        let mut sys = single(&fused_prefix(vec![0xb671, 0x6812, 0xe7fe]), |s| {
            cpu(s, 0).reg.r[2] = 0xe000_ed04; // ICSR
        });
        sys.mpu0.write(reg::MAIR0, 0x44);
        sys.mpu0.write(reg::RNR, 0);
        sys.mpu0.write(reg::RBAR, 0x2000_0006);
        sys.mpu0.write(reg::RLAR, 0x2000_03e1);
        sys.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
        sys
    };
    check(make, 35);
    let mut sys = make();
    sys.run_until(Tick(35));
    assert!(cpu(&mut sys, 0).faultmask);
    assert!(sys.fused_ticks() >= 12);
}

#[test]
fn fused_self_modifying_code_sees_new_encoding() {
    let make = || {
        let mut code = vec![0x3401; 12]; // adds r4,#1
        code.extend([0x8008, 0xe001, 0xbf00, 0xbf00, 0x2201, 0xe7fe]);
        single(&code, |s| {
            cpu(s, 0).reg.r[0] = 0x2207; // movs r2,#7
            cpu(s, 0).reg.r[1] = 0x2000_0020;
        })
    };
    check(make, 40);
    let mut sys = make();
    sys.run_until(Tick(40));
    assert_eq!(reg(&mut sys, 0, 2), 7);
    assert!(sys.fused_ticks() >= 12);
}

#[test]
fn fused_entry_invalid_thumb_state() {
    for (core, dual_core) in [(0, false), (0, true), (1, true)] {
        let make = || {
            let mut sys = settled(if dual_core {
                dual(&COUNTER, &COUNTER, |_| {})
            } else {
                single(&COUNTER, |_| {})
            });
            fault_handler(&mut sys, 6);
            let scs = if core == 0 {
                &mut sys.scs0
            } else {
                &mut sys.scs1
            };
            scs.write(0xD24, 1 << 18);
            cpu(&mut sys, core).reg.epsr_t = false;
            sys
        };
        check(make, 12);
        let mut sys = make();
        sys.run_until(Tick(sys.current_tick().0 + 1));
        let scs = if core == 0 { &sys.scs0 } else { &sys.scs1 };
        assert_eq!(scs.vectactive(), 6);
        assert_ne!(scs.cfsr() & (1 << 17), 0); // INVSTATE
    }
}

#[test]
fn fused_thread_bx_exc_return_value() {
    let code = fused_prefix(vec![0x4770]); // bx lr
    let make = || {
        single(&code, |sys| {
            cpu(sys, 0).reg.set_lr(0xffff_fff9);
            fault_handler(sys, 3);
        })
    };
    check(make, 20);
    let mut sys = make();
    sys.run_until(Tick(code.len() as u64));
    assert_eq!(cpu(&mut sys, 0).reg.pc(), 0xffff_fff8);
    assert_eq!(sys.scs0.vectactive(), 0);
}

#[test]
fn fused_handler_returns_via_bx_and_pop() {
    for handler in [
        &[0x3401, 0x3401, 0x4770][..],
        &[0x3401, 0x3401, 0xb500, 0xbd00][..],
        &[0x3401, 0x3401, 0xb500, 0xf85d, 0xfb04][..],
    ] {
        let make = || {
            let mut sys = single(&[0xe7fe], |_| {});
            load(handler, 0x2000_0200, &mut sys);
            vector(&mut sys, 15, 0x2000_0200);
            sys.scs0.write(0xD24, 1 << 18); // enable UsageFault, harmless here
            sys.scs0.write(0xD04, 1 << 26); // pend SysTick
            sys
        };
        check(make, 50);
        let mut sys = make();
        sys.run_until(Tick(50));
        assert!(sys.fused_ticks() > 20);
        assert_eq!(sys.scs0.vectactive(), 0);
    }
}

#[test]
fn fused_table_branch_mmio_read_exits() {
    let make = || {
        let mut sys = single(&fused_prefix(vec![0xe8d1, 0xf002, 0xe7fe]), |s| {
            cpu(s, 0).reg.r[1] = 0xe000_ed04; // ICSR
            cpu(s, 0).reg.r[2] = 0;
        });
        fault_handler(&mut sys, 6);
        sys
    };
    check(make, 30);
    let mut sys = make();
    sys.run_until(Tick(30));
    assert!(sys.fused_ticks() >= 12);
}

#[test]
fn fused_systick_deadline_is_exact() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let make = || {
        let mut sys = single(&COUNTER, |s| {
            s.scs0.systick_write(SYST_RVR, 63, 0);
            s.scs0
                .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        });
        load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
        vector(&mut sys, 15, 0x2000_0200);
        sys
    };
    check(make, 140);
    let mut sys = make();
    sys.run_until(Tick(256));
    assert!(reg(&mut sys, 0, 5) >= 3);
    assert!(sys.fused_ticks() > 100);
}

#[test]
fn fused_pio_window_ends_at_systick_deadline() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let make = || {
        let mut sys = single(&COUNTER, |s| {
            s.scs0.systick_write(SYST_RVR, 63, 0);
            s.scs0
                .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        });
        load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
        vector(&mut sys, 15, 0x2000_0200);
        route_pad(&mut sys.periph, 25, 6);
        arm_pio(
            &mut sys.periph.pio0,
            &[0xE081, 0xE001, 0xE000],
            1,
            25,
            Tick(0),
        );
        sys
    };
    check(make, 140);
    let mut sys = make();
    sys.run_until(Tick(256));
    assert!(sys.fused_ticks() > 100);
    assert!(reg(&mut sys, 0, 5) >= 3, "SysTick handler must run");
}

/// The single-core batch path is taken: a parked loop, a counter, and a
/// disabled pending NVIC bit (inert for `check_pending_irqs`, so it must
/// not refuse windows) in either NVIC word.
#[test]
fn single_core_batch_path_is_taken() {
    let mut sys = parked_loop();
    sys.run_until(Tick(100_000));
    assert!(
        sys.batched_ticks() >= 99_000,
        "parked loop batched only {} of 100000 ticks",
        sys.batched_ticks()
    );
    let mut sys = single(&COUNTER, |_| {});
    sys.run_until(Tick(10_000));
    assert_eq!(reg(&mut sys, 0, 4), 5_000, "core0 ran every tick");
    assert!(sys.batched_ticks() >= 9_900, "counter batched");
    assert!(sys.fused_ticks() >= 9_900, "counter fused");
    for irq in [5u8, 40] {
        let make = move || {
            settled(single(&COUNTER, |s| {
                s.nvic0.set_pending(irq);
            }))
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.nvic0.is_pending(irq));
        assert!(
            probe.batched_ticks() >= 2_900,
            "IRQ {irq} disabled pending: batched {}",
            probe.batched_ticks()
        );
        check(make, 100);
    }
    if let Some(elf) =
        mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), "blink_sio")
    {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys.run_until(Tick(100_000));
        assert!(
            sys.batched_ticks() >= 90_000,
            "blink_sio batched only {} of 100000 ticks",
            sys.batched_ticks()
        );
    }
}

/// An enabled pending IRQ in NVIC word 0 (IRQ 5) or word 1 (IRQ 40, the
/// range of UART / SPI / PIO lines) refuses the window, on core 0 alone,
/// or on either core with core 1 running: it is taken on the next settle,
/// not at the end of a batch. The handler logs the interrupted core's
/// loop counter r4 at entry (array at r7).
#[test]
fn enabled_pending_irq_in_either_nvic_word_refuses_window() {
    for irq in [5u8, 40] {
        for (core1_runs, core) in [(false, 0usize), (true, 0), (true, 1)] {
            eprintln!("irq {irq} core1 runs {core1_runs} core {core}");
            let make = move || {
                let poke = move |s: &mut Rp2350System| {
                    cpu(s, core).reg.r[7] = 0x2001_0000;
                    let n = nvic(s, core);
                    n.write_reg(0x100 + 4 * (irq as u32 / 32), 1 << (irq % 32));
                    n.set_pending(irq);
                };
                let mut sys = if core1_runs {
                    dual(&COUNTER, &COUNTER, poke)
                } else {
                    single(&COUNTER, poke)
                };
                // Handler: str r4,[r7]; adds r7,#4; bx lr
                load(&[0x603C, 0x3704, 0x4770], 0x2000_0200, &mut sys);
                vector(&mut sys, 16 + irq as u32, 0x2000_0200);
                sys
            };
            let mut probe = make();
            probe.run_until(Tick(200));
            assert_eq!(
                reg(&mut probe, core, 7),
                0x2001_0004,
                "core{core} took IRQ {irq} once"
            );
            assert!(
                probe.bus.sram().read32(0x2001_0000).unwrap() <= 1,
                "core{core} took IRQ {irq} on the first settle"
            );
            check(make, 100);
        }
    }
}

/// A CPU error that halts the system (UDF under
/// `FaultPolicy::HaltBeforeDelivery`) inside a batch, on core 0 alone or
/// on either core with core 1 running: the halting tick stays unadvanced
/// and is not settled, as in `step_one`.
#[test]
fn halting_cpu_error_inside_batch() {
    use mimop_rp2350::system::FaultPolicy;
    // nop x20; udf #0
    let faulting: Vec<u16> = [0xBF00u16; 20].into_iter().chain([0xDE00]).collect();
    for (core1_runs, core) in [(false, 0usize), (true, 0), (true, 1)] {
        eprintln!("core1 runs {core1_runs} core {core}");
        let make = || {
            let mut sys = if !core1_runs {
                single(&faulting, |_| {})
            } else if core == 0 {
                dual(&faulting, &COUNTER, |_| {})
            } else {
                dual(&COUNTER, &faulting, |_| {})
            };
            sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(200));
        assert!(probe.is_halted());
        if core1_runs {
            assert!(probe.fused_dual_ticks() > 0);
        }
        assert_eq!(probe.current_tick(), Tick(20), "halted on the UDF tick");
        assert!(probe.batched_ticks() >= 19, "UDF ran inside a batch");
        let reason = probe.halt_reason().unwrap_or_default().to_string();
        assert!(reason.starts_with(&format!("core{core} ")), "{reason}");
        check(make, 30);
    }
}

/// `run_until` backs off from windows on firmware that touches MMIO on two
/// of every three ticks (each core polls TIMER0 INTR: `ldr r1,[r5];
/// adds r2,#1; b <ldr>`, core 1 one tick behind), where a batch skips at
/// most one settle, but keeps batching when only core 0 polls (two quiet
/// ticks per batch). Both stay equivalent to `step_one`.
#[test]
fn short_batches_back_off() {
    const POLL: [u16; 3] = [0x6829, 0x3201, 0xE7FC];
    // nop; then POLL (same branch offset)
    const LATE_POLL: [u16; 4] = [0xBF00, 0x6829, 0x3201, 0xE7FC];
    for both_poll in [true, false] {
        eprintln!("both poll: {both_poll}");
        let make = || {
            dual(&POLL, if both_poll { &LATE_POLL } else { &[0xE7FE] }, |s| {
                for core in 0..2 {
                    cpu(s, core).reg.r[5] = 0x400B_003C;
                }
            })
        };
        let mut probe = make();
        probe.run_until(Tick(30_000));
        assert_eq!(reg(&mut probe, 0, 2), 10_000, "core0 polled every 3 ticks");
        let batched = probe.batched_ticks();
        if both_poll {
            assert_eq!(reg(&mut probe, 1, 2), 10_000, "core1 polled every 3 ticks");
            assert!(batched < 3_000, "backed off: batched {batched}");
        } else {
            assert!(batched >= 27_000, "kept batching: batched {batched}");
        }
        check(make, 300);
    }
}

#[test]
fn pio_fractional_delay_and_sideset() {
    let make = || {
        let mut sys = parked_loop();
        route_pad(&mut sys.periph, 25, 6);
        let pio = &mut sys.periph.pio0;
        arm_pio(pio, &[0xF201, 0xE200], 1, 25, Tick(0));
        pio.clkdiv[0].frac = 0x55;
        pio.sm_config[0].sideset_base = 25;
        pio.sm_config[0].side_set.count = 1;
        pio.sideset_count_hw[0] = 1;
        sys
    };
    let mut probe = make();
    let mut levels = Vec::new();
    for _ in 0..50 {
        probe.step_one();
        levels.push(probe.periph.pio0.gpio_out() & (1 << 25));
    }
    assert!(levels.contains(&0) && levels.contains(&(1 << 25)));
    assert_eq!(probe.periph.pio0.clkdiv[0].frac, 0x55);
    check_pio(make);
}

#[test]
fn pio_two_sms_irq_wait_and_autopull() {
    let pair = || {
        let mut sys = parked_loop();
        let pio = &mut sys.periph.pio0;
        pio.instr_mem[..4].copy_from_slice(&[0xC004, 0x0000, 0x20C4, 0x0002]);
        pio.sm_config[0].wrap_top = 1;
        pio.sm_config[1].wrap_bottom = 2;
        pio.sm_config[1].wrap_top = 3;
        pio.sm[1].pc = 2;
        pio.clkdiv[0].int = 1;
        pio.clkdiv[1].int = 3;
        pio.clkdiv[1].frac = 0xC0;
        pio.set_ctrl(3, Tick(0));
        sys
    };
    let mut probe = pair();
    let mut wait_advanced = false;
    for _ in 0..100 {
        probe.step_one();
        wait_advanced |= probe.periph.pio0.sm[1].pc != 2;
    }
    assert!(wait_advanced, "WAIT 1 IRQ 4 completed");
    check_pio(pair);

    let autopull = || {
        let mut sys = parked_loop();
        let code: [u16; 3] = [0x6008, 0x681A, 0xE7FC];
        let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
        sys.bus.sram_mut().load(0x2000_0000, &bytes);
        let pio = &mut sys.periph.pio0;
        arm_pio(pio, &[0x6020, 0x0000], 2, 25, Tick(0));
        pio.sm_config[0].autopull = true;
        pio.sm_config[0].out_shift_right = true;
        pio.write_reg(0x010, 0x1234_5678, WriteKind::Normal, Tick(0));
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.reg.r[0] = 0x1234_5678;
        state.reg.r[1] = 0x5020_0010;
        state.reg.r[3] = 0x5020_0004;
        sys
    };
    let mut probe = autopull();
    probe.run_until(Tick(300));
    assert!(probe.batched_ticks() > 0);
    assert_eq!(probe.periph.pio0.sm[0].x, 0x1234_5678);
    check_pio(autopull);
}

#[test]
fn pio_host_forced_exec_segments() {
    let mut reference = pio_loop();
    let mut candidate = pio_loop();
    for target in (101..=808).step_by(101) {
        for sys in [&mut reference, &mut candidate] {
            sys.periph
                .pio0
                .write_reg(0x0D8, 0xE021, WriteKind::Normal, sys.current_tick());
            assert_eq!(sys.periph.pio0.sm[0].x, 1);
        }
        while reference.current_tick().0 < target {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(
            &reference,
            &candidate,
            &format!("forced EXEC tick {target}"),
        );
        assert_eq!(
            format!("{:?}", reference.periph.pio0.sm),
            format!("{:?}", candidate.periph.pio0.sm)
        );
        assert_eq!(
            reference.periph.pio0.next_due(),
            candidate.periph.pio0.next_due()
        );
    }
    assert!(candidate.batched_ticks() > 0);
}

#[test]
fn fused_dual_cross_core_code_write() {
    for writer in 0..2 {
        let make = || {
            let store = [0xBF00, 0x6013, 0xE7FE];
            let target = [0xBF00, 0xBF00, 0xE7FD];
            let (a, b) = if writer == 0 {
                (&store, &target)
            } else {
                (&target, &store)
            };
            dual(a, b, |s| {
                cpu(s, writer).reg.r[2] = if writer == 0 {
                    CORE1_CODE + 2
                } else {
                    0x2000_0002
                };
                cpu(s, writer).reg.r[3] = 0xE7FD_3401;
            })
        };
        check(make, 20);
        let mut s = make();
        s.run_until(Tick(20));
        assert!(s.fused_dual_ticks() > 0);
        assert!(reg(&mut s, 1 - writer, 4) > 0);
    }
}

#[test]
fn fused_dual_counts_exiting_tick_once() {
    for exiting in 0..2 {
        let make = || {
            let code = [0xBF00, 0xBF00, 0xBF40, 0xE7FE];
            if exiting == 0 {
                dual(&code, &COUNTER, |_| {})
            } else {
                dual(&COUNTER, &code, |_| {})
            }
        };
        let mut reference = make();
        let mut candidate = make();
        // Settle initial host state before measuring the next window.
        reference.step_one();
        candidate.step_one();
        let before = candidate.fused_dual_ticks();
        for _ in 0..9 {
            reference.step_one();
        }
        candidate.run_until(Tick(10));
        assert_same(&reference, &candidate, "exiting tick");
        // The final tick uses step_one because the window ends at limit - 1.
        assert_eq!(candidate.fused_dual_ticks() - before, 8);
        assert_eq!(candidate.batch_exits(), 1);
    }
}

#[test]
fn fused_dual_mpu_policy() {
    use mimop_rp2350::mpu::{ctrl, reg as mr};
    for protected in 0..2 {
        for negative in [false, true] {
            let make = || {
                let code = fused_prefix(vec![0x6013, 0xe7fe]);
                let mut s = dual(&code, &code, |s| {
                    for core in 0..2 {
                        cpu(s, core).reg.r[2] = 0x2001_0000;
                        cpu(s, core).reg.r[3] = 42 + core as u32;
                    }
                    cpu(s, protected).set_control(1);
                    cpu(s, protected).basepri = 0x80;
                    cpu(s, protected).faultmask = negative;
                    let mpu = if protected == 0 {
                        &mut s.mpu0
                    } else {
                        &mut s.mpu1
                    };
                    mpu.write(mr::MAIR0, 0x44);
                    // Code and vectors permit both privilege levels.
                    mpu.write(mr::RBAR, 0x2000_0002);
                    mpu.write(mr::RLAR, 0x2000_ffe1);
                    mpu.write(mr::RNR, 1);
                    // The data region permits only privileged writes.
                    mpu.write(mr::RBAR, 0x2001_0000);
                    mpu.write(mr::RLAR, 0x2001_0021);
                    mpu.write(mr::RNR, 2);
                    mpu.write(mr::RBAR, 0x2002_0002);
                    mpu.write(mr::RLAR, 0x2007_ffe1);
                    mpu.write(mr::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
                    let scs = if protected == 0 {
                        &mut s.scs0
                    } else {
                        &mut s.scs1
                    };
                    scs.write(0xd24, 1 << 16);
                });
                fault_handler(&mut s, 4);
                s
            };
            check(make, 30);
            let mut s = make();
            s.run_until(Tick(40));
            assert!(s.fused_dual_ticks() > 10);
            assert_eq!(cpu(&mut s, 1 - protected).reg.exception_number, 0);
            assert_eq!(
                cpu(&mut s, protected).reg.exception_number,
                if negative { 0 } else { 4 }
            );
        }
    }
}

#[test]
fn fused_dual_svc_and_sleep_exits() {
    for exiting in 0..2 {
        for insn in [0xdf00, 0xbf20, 0xbf30, 0xbf40] {
            let make = || {
                let code = fused_prefix(vec![insn, 0xe7fe]);
                let mut s = if exiting == 0 {
                    dual(&code, &COUNTER, |_| {})
                } else {
                    dual(&COUNTER, &code, |_| {})
                };
                load(&[0x3501, 0x4770], 0x2000_0300, &mut s);
                vector(&mut s, 11, 0x2000_0300);
                s
            };
            check(make, 35);
            let mut s = make();
            s.run_until(Tick(40));
            assert!(s.fused_dual_ticks() > 10);
        }
    }
}

#[test]
fn fused_dual_lazy_fp() {
    for fp_core in 0..2 {
        let make = || {
            let code = fused_prefix(vec![0xeeb0, 0x0a60, 0xe7fe]);
            dual(
                if fp_core == 0 { &code } else { &COUNTER },
                if fp_core == 1 { &code } else { &COUNTER },
                |s| {
                    let scs = if fp_core == 0 {
                        &mut s.scs0
                    } else {
                        &mut s.scs1
                    };
                    scs.write(0xd88, 0x00f0_0000);
                    scs.activate_lazy_fp(0x2003_0000, mimop_rp2350::scs::fpccr::HFRDY);
                    cpu(s, fp_core).reg.s[1] = 0x3f80_0000;
                },
            )
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(40));
        assert!(s.fused_dual_ticks() > 10);
        let scs = if fp_core == 0 { &s.scs0 } else { &s.scs1 };
        assert_eq!(scs.fpccr() & mimop_rp2350::scs::fpccr::LSPACT, 0);
    }
}

#[test]
fn fused_dual_txf_and_slow_exit_share_gpio_tail() {
    for writer in 0..2 {
        let make = || {
            let write = fused_prefix(vec![0x6008, 0xe7fe]);
            let signal = fused_prefix(vec![0xbf40, 0xe7fe]);
            let (a, b) = if writer == 0 {
                (&write, &signal)
            } else {
                (&signal, &write)
            };
            dual(a, b, |s| {
                cpu(s, writer).reg.r[0] = 0x55;
                cpu(s, writer).reg.r[1] = 0x5020_0010;
            })
        };
        check(make, 25);
        let mut s = make();
        s.run_until(Tick(40));
        assert!(s.fused_dual_ticks() > 10);
    }
}

#[test]
fn fused_dual_core1_vfp_gate() {
    for enabled in [false, true] {
        let make = || {
            let code = fused_prefix(vec![0xee00, 0x0a10, 0xe7fe]);
            let mut s = dual(&[0xe7fe], &code, |s| {
                s.scs0.write(0xd88, if enabled { 0 } else { 0x00f0_0000 });
                s.scs1.write(0xd88, if enabled { 0x00f0_0000 } else { 0 });
                s.scs1.write(0xd24, 1 << 18);
                cpu(s, 1).reg.r[0] = 0x3f80_0000;
            });
            fault_handler(&mut s, 6);
            s
        };
        check(make, 25);
        let mut s = make();
        s.run_until(Tick(40));
        assert!(s.fused_dual_ticks() > 10);
        assert_eq!(
            cpu(&mut s, 1).reg.exception_number,
            if enabled { 0 } else { 6 }
        );
        assert_eq!(cpu(&mut s, 0).reg.exception_number, 0);
    }
}

#[test]
fn fused_dual_inline_pio_toggle() {
    let make = || {
        dual(&COUNTER, &COUNTER, |s| {
            route_pad(&mut s.periph, 0, 6);
            arm_pio(&mut s.periph.pio0, &[0xe081, 0xe001, 0xe000], 1, 0, Tick(0));
        })
    };
    compare_every_tick(make);
    check(make, 30);
    let mut s = make();
    s.run_until(Tick(100));
    assert!(s.fused_dual_ticks() > 90);
}

#[test]
fn fused_dual_core0_halt_skips_core1() {
    let make = || {
        let halt = fused_prefix(vec![0xbe00]); // BKPT halts even under Deliver.
        let store = fused_prefix(vec![0x6008, 0xe7fe]);
        dual(&halt, &store, |s| {
            s.set_fault_policy(mimop_rp2350::system::FaultPolicy::Deliver);
            cpu(s, 1).reg.r[0] = 42;
            cpu(s, 1).reg.r[1] = 0x2001_0000;
        })
    };
    check(make, 20);
    let mut s = make();
    s.run_until(Tick(40));
    assert!(s.is_halted());
    assert!(s.fused_dual_ticks() > 0);
    assert_eq!(s.current_tick(), Tick(12));
    assert_eq!(s.bus.sram().read32(0x2001_0000).unwrap(), 0);
    assert_eq!(cpu(&mut s, 1).pc(), CORE1_CODE + 24);
}

#[test]
fn fused_dual_core1_halt_keeps_core0_store() {
    let make = || {
        let halt = fused_prefix(vec![0xbe00]);
        let store = fused_prefix(vec![0x6008, 0xe7fe]);
        dual(&store, &halt, |s| {
            s.set_fault_policy(mimop_rp2350::system::FaultPolicy::Deliver);
            cpu(s, 0).reg.r[0] = 42;
            cpu(s, 0).reg.r[1] = 0x2001_0000;
        })
    };
    check(make, 20);
    let mut s = make();
    s.run_until(Tick(40));
    assert!(s.is_halted());
    assert!(s.fused_dual_ticks() > 0);
    assert_eq!(s.current_tick(), Tick(12));
    assert_eq!(s.bus.sram().read32(0x2001_0000).unwrap(), 42);
    assert_eq!(cpu(&mut s, 0).pc(), 0x2000_001a);
}

#[test]
fn fetch_window_sees_repeated_instruction_rewrites() {
    let make = || {
        single(&[0x8008, 0x2200, 0x3001, 0xe7fb], |s| {
            cpu(s, 0).reg.r[0] = 0x2201;
            cpu(s, 0).reg.r[1] = 0x2000_0002;
        })
    };
    check(make, 32);
    let mut sys = make();
    sys.run_until(Tick(32));
    assert_eq!(reg(&mut sys, 0, 2), 8);
    assert!(sys.fused_ticks() > 0);
}

#[test]
fn fetch_window_crosses_per_core_region_boundaries() {
    use mimop_rp2350::mpu::{ctrl, reg as mr};
    for dual_core in [false, true] {
        for xn in [false, true] {
            let make = || {
                let mut code = vec![0x3401; 16];
                code.extend([0x3501, 0xe7ed]); // branch to start
                let mut s = if dual_core {
                    dual(&code, &[], |s| cpu(s, 1).set_pc(0x2000_0000))
                } else {
                    single(&code, |_| {})
                };
                let (mpu, scs) = if dual_core {
                    (&mut s.mpu1, &mut s.scs1)
                } else {
                    (&mut s.mpu0, &mut s.scs0)
                };
                mpu.write(mr::MAIR0, 0x44);
                mpu.write(mr::RBAR, 0x2000_0002);
                mpu.write(mr::RLAR, 0x2000_0001);
                mpu.write(mr::RNR, 1);
                mpu.write(mr::RBAR, 0x2000_0022 | u32::from(xn));
                mpu.write(mr::RLAR, 0x2000_0021);
                mpu.write(mr::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
                scs.write(0xd24, 1 << 16);
                fault_handler(&mut s, 4);
                s
            };
            check(make, 40);
            let mut s = make();
            s.run_until(Tick(40));
            assert_eq!(
                cpu(&mut s, usize::from(dual_core)).exception_number,
                if xn { 4 } else { 0 }
            );
            assert!(
                if dual_core {
                    s.fused_dual_ticks()
                } else {
                    s.fused_ticks()
                } > 0
            );
            if dual_core {
                assert_eq!(reg(&mut s, 0, 5), 2);
            }
        }
    }
}

#[test]
fn wide_fetch_crosses_mpu_region_boundary() {
    use mimop_rp2350::{
        mpu::{ctrl, reg as mr},
        scs::cfsr,
    };

    const BASE: u32 = 0x2000_0000;
    for xn in [false, true] {
        let make = || {
            let mut code = vec![0x3401; 15]; // adds r4, #1
            code.extend([0xf241, 0x2534, 0xe7fe]); // movw r5, #0x1234 crossing BASE+32
            single(&code, |s| {
                s.mpu0.write(mr::MAIR0, 0x44);
                for (index, start, attrs) in [(0, BASE, 2), (1, BASE + 32, 2 | u32::from(xn))] {
                    s.mpu0.write(mr::RNR, index);
                    s.mpu0.write(mr::RBAR, start | attrs);
                    s.mpu0.write(mr::RLAR, start | 1);
                }
                s.mpu0.write(mr::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
                s.scs0.write(0xd24, 1 << 16); // MEMFAULTENA
                fault_handler(s, 4);
            })
        };
        check(make, 18);
        let (mut reference, mut fused) = (settled(make()), settled(make()));
        // run_until reserves its final tick for normal settling. Leave that
        // tick for the branch-to-self after MOVW (or in the fault handler).
        for _ in 1..17 {
            reference.step_one();
        }
        fused.run_until(Tick(17));
        assert_same(&reference, &fused, "wide fetch at region cut");
        assert_eq!(fused.fused_ticks(), 15);
        for s in [&mut reference, &mut fused] {
            assert_eq!(reg(s, 0, 4), 15);
            if xn {
                assert_eq!(cpu(s, 0).exception_number, 4);
                assert_eq!(s.scs0.cfsr(), cfsr::IACCVIOL);
                assert_eq!(s.scs0.mmfar(), 0);
                let sp = cpu(s, 0).reg.sp_main();
                assert_eq!(s.bus.sram().read32(sp + 24).unwrap(), BASE + 30);
                assert_eq!(reg(s, 0, 5), 0);
            } else {
                assert_eq!(s.scs0.cfsr(), 0);
                assert_eq!(cpu(s, 0).pc(), BASE + 34);
                assert_eq!(reg(s, 0, 5), 0x1234);
            }
        }
    }
}

#[test]
fn fused_fp_ready_memory_fault_and_initial_gate_rollback() {
    // The final VLDR faults after earlier transfers have established fp_ready.
    let loop_code = fused_prefix(vec![
        0xecb1, 0x0a02, // VLDMIA R1!, {S0,S1}
        0xeca2, 0x0a02, // VSTMIA R2!, {S0,S1}
        0xed91, 0x0a00, // VLDR S0, [R1]
        0xed82, 0x0a00, // VSTR S0, [R2]
        0xeef1, 0x0a10, // VMRS R0, FPSCR
        0xed93, 0x0a00, // VLDR S0, [R3] -- unmapped
        0xe7fe,
    ]);
    let first_fault = fused_prefix(vec![0xed93, 0x0a00, 0xe7fe]);
    for code in [&loop_code[..], &first_fault[..]] {
        let make = || {
            let mut sys = single(code, |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                s.scs0.write(0xd24, (1 << 17) | (1 << 18));
                let c = cpu(s, 0);
                c.reg.r[1] = 0x2000_0100;
                c.reg.r[2] = 0x2000_0180;
                c.reg.r[3] = 0x6000_0000;
                c.reg.clear_control_bits(4); // ASPEN=1, FPCA=0 at slice entry
                s.bus.sram_mut().load(0x2000_0100, &[1; 16]);
            });
            fault_handler(&mut sys, 5);
            fault_handler(&mut sys, 6);
            sys
        };
        check(make, 80);
        let mut probe = make();
        probe.run_until(Tick(80));
        assert!(matches!(cpu(&mut probe, 0).reg.exception_number, 5 | 6));
    }
}

#[test]
fn narrow_branch_at_last_executable_halfword() {
    use mimop_rp2350::mpu::{ctrl, reg};
    for mpu_cut in [false, true] {
        let make = || {
            single(&[], |s| {
                let mem = s.bus.sram();
                let start = if mpu_cut {
                    mem.base()
                } else {
                    mem.base() + mem.size() as u32 - 32
                };
                let mut code = [0x3401; 16];
                code[15] = 0xe7ef; // branch back to start
                load(&code, start, s);
                cpu(s, 0).set_pc(start);
                if mpu_cut {
                    s.mpu0.write(reg::MAIR0, 0x44);
                    s.mpu0.write(reg::RBAR, start | 2);
                    s.mpu0.write(reg::RLAR, start | 1);
                    s.mpu0.write(reg::RNR, 1);
                    s.mpu0.write(reg::RBAR, (start + 32) | 3);
                    s.mpu0.write(reg::RLAR, (start + 32) | 1);
                    s.mpu0.write(reg::CTRL, ctrl::ENABLE | ctrl::PRIVDEFENA);
                }
            })
        };
        check(make, 32);
        let mut s = make();
        s.run_until(Tick(32));
        assert_eq!(reg(&mut s, 0, 4), 30);
        assert!(s.fused_ticks() > 0);
    }
}

#[test]
fn store_replaces_cached_instruction_with_other_width() {
    let narrow = [0x2207, 0xbf00]; // movs r2,#7; nop
    let wide = [0xf04f, 0x0201]; // mov.w r2,#1
    for (old, new, result) in [(wide, narrow, 7), (narrow, wide, 1)] {
        let make = || {
            let mut code = vec![0x3401; 12];
            code.extend(old);
            code.extend([0x6008, 0xe7fb]); // str r0,[r1]; branch back to rewritten code
            single(&code, |s| {
                cpu(s, 0).r[0] = u32::from(new[0]) | (u32::from(new[1]) << 16);
                cpu(s, 0).r[1] = 0x2000_0018;
            })
        };
        check(make, 24);
        let mut s = make();
        s.run_until(Tick(24));
        assert_eq!(reg(&mut s, 0, 2), result);
        assert!(s.fused_ticks() > 0);
    }
}

#[test]
fn store_replaces_second_halfword_of_cached_instruction() {
    let make = || {
        let mut code = vec![0x3401; 12];
        code.extend([
            0xf04f, 0x0000, // mov.w r0,#0 (zero upper halfword in the cached word)
            0x804b, // strh r3,[r1,#2] changes the instruction to mov.w r2,#7
            0xe7fb, // branch back to mov.w
        ]);
        single(&code, |s| {
            cpu(s, 0).r[3] = 0x0207;
            cpu(s, 0).r[1] = 0x2000_0018;
        })
    };
    check(make, 24);
    let mut s = make();
    s.run_until(Tick(24));
    assert_eq!(reg(&mut s, 0, 2), 7);
    assert!(s.fused_ticks() > 0);
}

#[test]
fn data_access_memory_edges() {
    // r1 points to the last doubleword, r2 to the last word, r3 is unaligned.
    let edge_loop = [
        0x6010, 0x6815, // str r0,[r2]; ldr r5,[r2]
        0x70d0, 0x78d5, // strb/ldrb at the last byte
        0x8050, 0x8855, // strh/ldrh at the last halfword
        0xe9c1, 0x0500, 0xe9d1, 0x6700, // strd r0,r5; ldrd r6,r7
        0x681d, 0xe7f3, // unaligned ldr r5,[r3]; branch to start
    ];
    let run = |tail: &[u16]| {
        let make = || {
            single(&fused_prefix(tail.to_vec()), |s| {
                let regs = &mut cpu(s, 0).reg.r;
                regs[0] = 0x7654_3210;
                regs[1] = 0x2008_1ff8;
                regs[2] = 0x2008_1ffc;
                regs[3] = regs[1] + 1;
                regs[4] = 0; // prefix increments r4; the resulting address is still ROM
                fault_handler(s, 3);
            })
        };
        check(make, 40);
        let mut s = make();
        s.run_until(Tick(40));
        assert!(s.fused_ticks() >= 12);
        s
    };
    let mut s = run(&edge_loop);
    assert_eq!(s.scs0.cfsr(), 0);
    assert_eq!(reg(&mut s, 0, 6), 0x7654_3210);
    assert_eq!(reg(&mut s, 0, 7), 0x3210);

    let s = run(&[0xe9d3, 0x6700, 0xe7fe]); // misaligned ldrd
    assert_ne!(s.scs0.cfsr() & mimop_rp2350::scs::cfsr::UNALIGNED, 0);

    // §2.2.1 permits processor stores to immutable ROM. TinyUSB writes
    // its implicit EP0 control word through a null pointer.
    for store in [0x6020, 0x7020, 0x8020] {
        let s = run(&[store, 0xe7fe]);
        assert!(!s.is_halted());
        assert_eq!(s.bus.rom().as_slice(), &mimop_rp2350::bootrom::ROM_IMAGE);
    }
}

// --- Long windows (no CPU-only length cap) ---------------------------------
//
// Every case recreates the system at each target so one `run_until` call
// spans the whole distance. A stepped reference defines correctness; the
// explicit deadlines must stop the window at exactly the same tick.

/// Compare a single long window to `step_one` at targets around a deadline
/// `d`: before it, on it, and well past it.
fn compare_far_targets(make: impl Fn() -> Rp2350System, d: u64) {
    for target in [1_000, d - 2, d - 1, d, d + 1, d + 2, d + 5_000] {
        let mut reference = make();
        while reference.current_tick().0 < target && !reference.is_halted() {
            reference.step_one();
        }
        let mut candidate = make();
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("far tick {target}"));
    }
}

#[test]
fn watchdog_expiry_bounds_quiet_windows() {
    const DEADLINE: u64 = 10 * 150;
    let arm = |sys: &mut Rp2350System| {
        use mimop_rp2350::sysctrl;
        sysctrl::write(&mut sys.periph, 0x400d_8004, 10, WriteKind::Normal, 0);
        sysctrl::write(&mut sys.periph, 0x4010_8034, 11, WriteKind::Normal, 0);
        sysctrl::write(&mut sys.periph, 0x4010_8030, 1, WriteKind::Set, 0);
        sysctrl::write(&mut sys.periph, 0x400d_8000, 1 << 30, WriteKind::Set, 0);
    };
    for make in [
        Box::new(|| single(&COUNTER, arm)) as Box<dyn Fn() -> Rp2350System>,
        Box::new(|| dual(&COUNTER, &COUNTER, arm)),
        Box::new(|| single(&[0xbf30, 0xe7fd], arm)),
    ] {
        compare_far_targets(&make, DEADLINE);
        let mut sys = make();
        sys.run_until(Tick(DEADLINE));
        assert_eq!(sys.periph.sysctrl.watchdog.read(8, DEADLINE), 0);
        sys.run_until(Tick(DEADLINE + 1));
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick(DEADLINE + 1));
        assert_eq!(sys.periph.sysctrl.watchdog.read(8, DEADLINE + 1), 1);
    }
}

#[test]
fn watchdog_trigger_write_matches_step_one() {
    let make = || {
        single(&[0x6008, 0xe7fe], |sys| {
            cpu(sys, 0).reg.r[0] = 1 << 31;
            cpu(sys, 0).reg.r[1] = 0x400d_8000;
        })
    };
    let mut reference = make();
    assert!(reference.step_one());
    assert_eq!(reference.current_tick(), Tick(1));
    let mut candidate = make();
    candidate.run_until(Tick(1));
    assert_same(&reference, &candidate, "watchdog TRIGGER write");
}

#[test]
fn watchdog_reset_restarts_core1_identically_in_batch() {
    const DEADLINE: u64 = 1500;
    let make = || {
        dual(&COUNTER, &COUNTER, |sys| {
            use mimop_rp2350::sysctrl;
            sysctrl::write(&mut sys.periph, 0x4001_8008, 1 << 24, WriteKind::Normal, 0);
            sysctrl::write(&mut sys.periph, 0x400d_8004, 10, WriteKind::Normal, 0);
            sysctrl::write(&mut sys.periph, 0x4010_8034, 11, WriteKind::Normal, 0);
            sysctrl::write(&mut sys.periph, 0x4010_8030, 1, WriteKind::Set, 0);
            sysctrl::write(&mut sys.periph, 0x400d_8000, 1 << 30, WriteKind::Set, 0);
        })
    };
    compare_far_targets(make, DEADLINE);
    let mut sys = make();
    sys.run_until(Tick(DEADLINE + 1));
    assert!(!sys.core1_is_running());
    assert_eq!(sys.periph.sysctrl.watchdog.read(8, DEADLINE + 1), 1);
}

/// WFI with TIMER0 alarm 0's IRQ enabled; the handler clears INTR and counts
/// at 0x2001_0000. `wrap` moves the counter low half to 0xFFFF_FF00 first so
/// the alarm target crosses the 32-bit microsecond wrap.
fn wfi_timer_alarm(us: u32, wrap: bool) -> Rp2350System {
    let mut sys = single(&[0xBF30, 0xE7FD], |sys| {
        {
            let c = cpu(sys, 0);
            c.reg.r[1] = 1; // alarm 0 bit in TIMER0 INTR (W1C)
            c.reg.r[2] = 0x400B_003C; // TIMER0 INTR
            c.reg.r[3] = 0x2001_0000; // SRAM counter
        }
        if wrap {
            sys.periph.timer0.write(Tick(0), 0x04, 0xFFFF_FF00); // TIMELW
            sys.periph.timer0.write(Tick(0), 0x00, 0); // TIMEHW
        }
        sys.nvic0.write_reg(0x100, 1); // TIMER_IRQ_0
        sys.periph.timer0.write(Tick(0), 0x40, 1); // INTE
        sys.periph.timer0.write(Tick(0), 0x10, us); // ALARM0
    });
    load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
    vector(&mut sys, 16, 0x2000_0200);
    sys
}

#[test]
fn long_window_wfi_timer_irq_matches_step_one() {
    const D: u64 = 200 * 150; // 200 us at 150 ticks/us
    let make = || wfi_timer_alarm(200, false);
    let mut probe = make();
    probe.run_until(Tick(D + 5_000));
    assert_eq!(
        probe.bus.sram().read32(0x2001_0000),
        Some(1),
        "handler must run exactly once"
    );
    compare_far_targets(make, D);
}

/// A WFI retiring inside the first window must still take the O(1) all-asleep
/// skip for the rest of that window, not run ~150k no-op `step_core`s.
#[test]
fn long_window_wfi_entered_mid_window_skips_in_o1() {
    const D: u64 = 1_000 * 150;
    let make = || wfi_timer_alarm(1_000, false);
    let mut probe = make();
    probe.run_until(Tick(151_000));
    assert_eq!(probe.current_tick(), Tick(151_000));
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    assert!(
        probe.asleep_skipped_ticks() > 140_000,
        "mid-window WFI must skip the idle ticks in O(1): {}",
        probe.asleep_skipped_ticks()
    );
    compare_far_targets(make, D);
}

/// Dual-core variant: core 0 WFIs at once, core 1 runs a few nops then WFEs,
/// so the second core falls asleep mid-window.
#[test]
fn long_window_dual_wfi_entered_mid_window_skips_in_o1() {
    const D: u64 = 1_000 * 150;
    let make = || {
        let mut sys = dual(
            &[0xBF30, 0xE7FD],
            &[0xBF00, 0xBF00, 0xBF20, 0xE7FD],
            |sys| {
                for core in 0..2 {
                    let c = cpu(sys, core);
                    c.reg.r[1] = 1;
                    c.reg.r[2] = 0x400B_003C;
                    c.reg.r[3] = 0x2001_0000 + 8 * core as u32;
                }
                sys.nvic0.write_reg(0x100, 1);
                sys.periph.timer0.write(Tick(0), 0x40, 1);
                sys.periph.timer0.write(Tick(0), 0x10, 1_000);
            },
        );
        load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
        vector(&mut sys, 16, 0x2000_0200);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(D + 1_000));
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    assert!(
        probe.asleep_skipped_ticks() > 140_000,
        "both cores asleep mid-window must skip in O(1): {}",
        probe.asleep_skipped_ticks()
    );
    compare_far_targets(make, D);
}

#[test]
fn long_window_dual_wfi_timer_irq_matches_step_one() {
    const D: u64 = 200 * 150;
    // Core 0 sleeps in WFI, core 1 in WFE with the same IRQ line pending but
    // disabled (so it stays asleep); only core 0 takes the handler.
    let make = || {
        let mut sys = dual(&[0xBF30, 0xE7FD], &[0xBF20, 0xE7FD], |sys| {
            for core in 0..2 {
                let c = cpu(sys, core);
                c.reg.r[1] = 1;
                c.reg.r[2] = 0x400B_003C;
                c.reg.r[3] = 0x2001_0000 + 8 * core as u32;
            }
            sys.nvic0.write_reg(0x100, 1);
            sys.periph.timer0.write(Tick(0), 0x40, 1);
            sys.periph.timer0.write(Tick(0), 0x10, 200);
        });
        load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
        vector(&mut sys, 16, 0x2000_0200);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(D + 5_000));
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    assert_eq!(probe.bus.sram().read32(0x2001_0008), Some(0));
    compare_far_targets(make, D);
}

/// Busy `adds r4,#1` loop with SysTick's handler counting in r5 (not
/// exception-stacked). The ref-clock variant uses a shorter reload to keep
/// the stepped reference quick in debug builds.
fn systick_busy_loop(clksource: bool) -> (Rp2350System, u64) {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let rvr = if clksource { 9_999 } else { 199 };
    let mut sys = single(&COUNTER, |sys| {
        cpu(sys, 0).reg.r[5] = 0;
        sys.scs0.systick_write(SYST_RVR, rvr, 0);
        let mut value = csr::ENABLE | csr::TICKINT;
        if clksource {
            value |= csr::CLKSOURCE;
        }
        sys.scs0.systick_write(SYST_CSR, value, 0);
    });
    load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
    vector(&mut sys, 15, 0x2000_0200);
    let clocks_per_tick = if clksource { 1 } else { 150 };
    (sys, (u64::from(rvr) + 1) * clocks_per_tick)
}

#[test]
fn long_window_systick_busy_loop_matches_step_one() {
    for clksource in [true, false] {
        let (mut probe, d) = systick_busy_loop(clksource);
        probe.run_until(Tick(d + 5_000));
        assert_eq!(reg(&mut probe, 0, 5), 1, "SysTick handler must run once");
        let make = || systick_busy_loop(clksource).0;
        compare_far_targets(make, d);
    }
}

#[test]
fn long_window_paced_uart_arrival_matches_step_one() {
    use mimop::board::UartRxAccept;
    let mut sys = single(&COUNTER, |_| {});
    sys.periph.uart0.write(0x030, 0x201); // UARTEN | RXE
    sys.set_uart_rx_baud_override(0, Some(115_200));
    let UartRxAccept::Accepted {
        due_tick: Some(d), ..
    } = sys.push_uart_rx_paced(0, b'X')
    else {
        panic!("paced RX byte must be accepted");
    };
    assert!(
        d > 5_000,
        "RX deadline must be thousands of ticks away: {d}"
    );
    let make = || {
        let mut sys = single(&COUNTER, |_| {});
        sys.periph.uart0.write(0x030, 0x201);
        sys.set_uart_rx_baud_override(0, Some(115_200));
        assert!(sys.push_uart_rx_paced(0, b'X').is_accepted());
        sys
    };
    compare_far_targets(make, d);
}

#[test]
fn uart_rx_tx_rt_irq_lines_match_step_one_across_windows() {
    for (port, mask, paced) in [
        (0usize, 1 << 4, true),
        (1, 1 << 4, true),
        (0, 1 << 5, false),
        (0, 1 << 6, true),
    ] {
        let make = || {
            let mut sys = single(&COUNTER, |s| {
                s.nvic0.write_reg(0x104, 1 << (33 + port as u32 - 32));
            });
            load(&[0x4770], 0x2000_0200, &mut sys);
            vector(&mut sys, 49 + port as u32, 0x2000_0200);
            let uart = if port == 0 {
                &mut sys.periph.uart0
            } else {
                &mut sys.periph.uart1
            };
            uart.write(0x024, 1);
            uart.write(0x02c, 0);
            uart.write(0x030, 0x301);
            uart.write(0x038, mask);
            if paced {
                sys.set_uart_rx_baud_override(port as u8, Some(115_200));
                assert!(sys.push_uart_rx_paced(port as u8, b'X').is_accepted());
            } else {
                uart.write(0, b'X' as u32);
                uart.commit_due_tx(0);
            }
            sys
        };
        let (mut reference, mut candidate) = (make(), make());
        let due = if port == 0 {
            reference.periph.uart0.next_wire_due()
        } else {
            reference.periph.uart1.next_wire_due()
        };
        assert!(
            due > 1 && due < 100_000,
            "UART{port} mask {mask:#x} due {due}"
        );
        let mut irq_seen = false;
        let mut targets = vec![
            1,
            2,
            31,
            1_000,
            due - 1,
            due,
            due + 1,
            12_000,
            13_000,
            100_000,
        ];
        targets.sort_unstable();
        targets.dedup();
        for target in targets {
            while reference.current_tick().0 < target {
                reference.step_one();
                irq_seen |= reference.nvic0.is_active(33 + port as u8)
                    || reference.nvic0.pending_word(1) & (1 << (1 + port)) != 0;
            }
            candidate.run_until(Tick(target));
            assert_same(
                &reference,
                &candidate,
                &format!("UART{port} mask {mask:#x} tick {target}"),
            );
        }
        assert!(irq_seen, "UART{port} mask {mask:#x} never raised IRQ");
    }
}

#[test]
fn uart_mis_asserted_before_first_window_matches_step_one() {
    let make = || {
        let mut sys = single(&COUNTER, |s| {
            s.nvic0.write_reg(0x104, 1 << 1);
        });
        load(&[0x4770], 0x2000_0200, &mut sys);
        vector(&mut sys, 49, 0x2000_0200);
        sys.periph.uart0.write(0x024, 1);
        sys.periph.uart0.write(0x02c, 0);
        sys.periph.uart0.write(0x030, 0x101);
        sys.periph.uart0.write(0, b'X' as u32);
        sys.step_one();
        sys.periph.uart0.write(0x038, 1 << 5);
        assert!(sys.periph.uart0.has_pending_interrupt());
        sys
    };
    check(make, 40);
}

#[test]
fn sdk_uart_rx_handler_echo_matches_step_one() {
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&fw.uart_advanced).unwrap();
        sys.run_until(Tick(2_000_000));
        assert_eq!(sys.periph.uart0.drain_tx(), b"\nHello, uart interrupts\n");
        assert!(sys.push_uart_rx_paced(0, b'A').is_accepted());
        sys
    };
    let (mut reference, mut candidate) = (make(), make());
    for target in [2_000_001, 2_005_000, 2_013_000, 2_030_000, 2_060_000] {
        while reference.current_tick().0 < target {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(
            &reference,
            &candidate,
            &format!("UART RX echo tick {target}"),
        );
    }
    assert_eq!(reference.periph.uart0.drain_tx(), b"B");
    assert_eq!(candidate.periph.uart0.drain_tx(), b"B");
}

/// The UART RX deadline must bound the window even when the CPU never reads
/// the byte: an RX-DREQ DMA channel consumes it on the very next tick, so
/// dropping `due = due.min(rx_due)` moves the transfer (and its SRAM write).
#[test]
fn long_window_uart_rx_dreq_dma_matches_step_one() {
    use mimop::board::UartRxAccept;
    let build = || {
        let mut sys = single(&COUNTER, |_| {});
        sys.periph.uart0.write(0x030, 0x201); // UARTEN | RXE
        sys.set_uart_rx_baud_override(0, Some(115_200));
        let UartRxAccept::Accepted {
            due_tick: Some(d), ..
        } = sys.push_uart_rx_paced(0, b'X')
        else {
            panic!("paced RX byte must be accepted")
        };
        sys.periph.uart0.write(0x048, 1); // UARTDMACR.RXDMAE (PL011 ignores it)
        sys.dma.write_reg(0, 0x4007_0000, WriteKind::Normal); // UART0 DR
        sys.dma.write_reg(4, 0x2000_3000, WriteKind::Normal); // SRAM
        sys.dma.write_reg(8, 1, WriteKind::Normal);
        // EN | byte | INCR_WRITE | TREQ_SEL=DREQ_UART0_RX (29).
        sys.dma
            .write_reg(12, 1 | (1 << 6) | (29 << 17), WriteKind::Normal);
        (sys, d)
    };
    let (_, d) = build();
    assert!(
        d > 5_000,
        "RX deadline must be thousands of ticks away: {d}"
    );
    compare_far_targets(|| build().0, d);
}

#[test]
fn long_window_timer_alarm_across_32bit_wrap_matches_step_one() {
    // From 0xFFFF_FF00 the counter wraps after 0x100 us, then needs another
    // 0x20 us to reach the alarm target.
    const D: u64 = 0x120 * 150;
    let make = || wfi_timer_alarm(0x20, true);
    let mut probe = make();
    probe.run_until(Tick(D + 5_000));
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    compare_far_targets(make, D);
}

#[test]
fn long_window_near_u64_max_matches_step_one() {
    let start = u64::MAX - 50_000;
    let targets = |d: u64| {
        vec![
            start + 1,
            start + 64,
            start + 1_000,
            d.saturating_sub(2),
            d.saturating_sub(1),
            d,
            d.saturating_add(1),
            u64::MAX,
        ]
    };
    let compare = |make: &dyn Fn() -> Rp2350System, ds: &[u64]| {
        for d in ds {
            for target in targets(*d) {
                let mut reference = make();
                while reference.current_tick().0 < target && !reference.is_halted() {
                    reference.step_one();
                }
                let mut candidate = make();
                candidate.run_until(Tick(target));
                assert_same(&reference, &candidate, &format!("near-max tick {target}"));
            }
        }
    };

    // (i) All cores asleep, no deadline at all: the whole window is skipped
    // in O(1), including the final window that ends at u64::MAX - 1.
    let asleep = || {
        let mut sys = single(&[0xBF30, 0xE7FD], |_| {});
        sys.current_tick = Tick(start);
        sys
    };
    compare(&asleep, &[u64::MAX]);

    // (ii) Busy loop with an alarm past u64::MAX: Timer::next_due must
    // saturate rather than overflow in debug, and the alarm is unreachable.
    let alarm = || {
        let mut sys = single(&COUNTER, |_| {});
        sys.current_tick = Tick(start);
        sys.nvic0.write_reg(0x100, 1);
        sys.periph.timer0.write(sys.current_tick, 0x40, 1);
        sys.periph.timer0.write(sys.current_tick, 0x10, 500);
        sys
    };
    compare(&alarm, &[u64::MAX]);

    // (iii) Firmware touching MMIO every instruction: windows break at once
    // and run_until's backoff computes retry_at near u64::MAX.
    let mmio = || {
        let mut sys = single(&[0x6809, 0xE7FD], |sys| {
            cpu(sys, 0).reg.r[1] = 0xE000_ED04; // ICSR
        });
        sys.current_tick = Tick(start);
        sys
    };
    compare(&mmio, &[u64::MAX]);

    // step_one itself advances by +1, so it can enter tick u64::MAX from
    // u64::MAX - 1 but can never step past it. The comparisons above stop at
    // u64::MAX for exactly that reason.
}

#[test]
fn long_window_batch_counter_guards_against_a_length_cap() {
    const ALARM_US: u32 = 667; // 100_050 ticks away
    const D: u64 = ALARM_US as u64 * 150;
    const END: Tick = Tick(200_000);
    let mut sys = wfi_timer_alarm(ALARM_US, false);
    sys.run_until(END);
    assert_eq!(sys.current_tick(), END);
    assert_eq!(sys.bus.sram().read32(0x2001_0000), Some(1));
    assert!(
        sys.batch_windows() <= 8,
        "alarm at {D} must not chop 200k ticks into 64-tick windows: {}",
        sys.batch_windows()
    );
    assert!(
        sys.batched_ticks() >= 195_000,
        "almost all ticks should be batched: {}",
        sys.batched_ticks()
    );
}

/// A DMA completion thousands of ticks into a long window must escape the
/// window on the very tick `step_one` would raise INTS0, with or without the
/// NVIC handler enabled on core 0.
#[test]
fn long_window_dma_completion_irq_matches_step_one() {
    // ldr r0,=0x5000040C (DMA INTS0, W1C); movs r1,#1; str r1,[r0];
    // ldr r2,=0x20010000; ldr r3,[r2]; adds r3,#1; str r3,[r2]; bx lr; .ltorg
    const DMA_IRQ_HANDLER: [u16; 12] = [
        0x4803, 0x2101, 0x6001, 0x4A03, 0x6813, 0x3301, 0x6013, 0x4770, 0x040C, 0x5000, 0x0000,
        0x2001,
    ];
    for nvic_enabled in [false, true] {
        let make = || {
            let mut sys = dma_case(0x2000_0100, 0x5020_0010, 12, 2, 0);
            slow_pio(&mut sys, 0, 100);
            sys.dma.write_reg(0x404, 1, WriteKind::Normal); // INTE0 bit 0
            if nvic_enabled {
                sys.scs0.write(0xD08, 0x2000_1000); // VTOR
                sys.nvic0.write_reg(0x100, 1 << 10); // DMA_IRQ_0
                load(&DMA_IRQ_HANDLER, 0x2000_0200, &mut sys);
                vector(&mut sys, 16 + 10, 0x2000_0200);
            }
            sys
        };
        let mut probe = make();
        let mut d = 0;
        while probe.dma.ints0() == 0 && !probe.is_halted() {
            probe.step_one();
            d = probe.current_tick().0;
        }
        assert!(
            d > 1_000,
            "completion must happen deep inside a window: {d}"
        );
        assert_eq!(probe.dma.ints0() & 1, 1);
        compare_far_targets(make, d);
        if nvic_enabled {
            let mut run = make();
            run.run_until(Tick(d + 100));
            assert_eq!(run.bus.sram().read32(0x2001_0000), Some(1));
        }
    }
}

/// Neither a single-core nor a dual-core awake fused loop may be chopped by
/// a reintroduced length cap: one entry must cover the whole quiet window.
#[test]
fn long_window_awake_fused_loop_is_not_chopped() {
    let mut sys = single(&COUNTER, |_| {});
    sys.run_until(Tick(100_000));
    assert!(
        sys.quiet_loop_entries() <= 2,
        "single-core awake window was chopped: {}",
        sys.quiet_loop_entries()
    );
    assert!(
        sys.fused_ticks() >= 99_000,
        "single-core awake window fused only {} ticks",
        sys.fused_ticks()
    );

    const ALARM_US: u32 = 200;
    const D: u64 = ALARM_US as u64 * 150;
    let make = || {
        dual(&COUNTER, &COUNTER, |sys| {
            sys.periph.timer0.write(Tick(0), 0x40, 1); // INTE alarm 0 (NVIC disabled)
            sys.periph.timer0.write(Tick(0), 0x10, ALARM_US);
        })
    };
    let mut probe = make();
    probe.run_until(Tick(D - 1));
    assert!(
        probe.quiet_loop_entries() <= 2,
        "dual-core awake window was chopped: {}",
        probe.quiet_loop_entries()
    );
    assert!(
        probe.fused_dual_ticks() >= D - 1_000,
        "dual-core awake window fused only {} ticks",
        probe.fused_dual_ticks()
    );
    compare_far_targets(make, D);
}

/// One `run_until` over an endless PIO status poll loop (no deadline, no
/// break) must arm and apply fast-forward in that same window. Without the
/// arming early exit the only hint came at the window's end, so a single long
/// call never fast-forwarded at all.
#[test]
fn long_window_single_call_arms_poll_fast_forward() {
    const END: u64 = 60_000;
    let make = || {
        poll_case(&POLL_WORD, |sys| {
            slow_pio(sys, 0, 20);
            poll_regs(sys, PIO0_BASE, TXF_FULL, 0x55);
        })
    };
    let mut probe = make();
    probe.run_until(Tick(END));
    assert_eq!(probe.current_tick().0, END);
    assert!(
        probe.poll_ff_ticks() * 10 > END * 9,
        "one call must fast-forward >90% of {END} ticks: {}",
        probe.poll_ff_ticks()
    );
    assert!(
        probe.batch_windows() <= 2,
        "arming must continue the same window: {} windows",
        probe.batch_windows()
    );
    compare_poll_ladder(make, &[1_000, 30_000, END]);
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config { cases: 16, failure_persistence: None, ..Default::default() })]
    #[test]
    fn reservation_random_loops(
        a in proptest::collection::vec(0u16..14,16..48),
        b in proptest::collection::vec(0u16..14,16..48),
        mut splits in proptest::collection::vec(1u64..2048,3..7)
    ) {
        splits.sort_unstable();
        let a = reservation_program(&a);
        let b = reservation_program(&b);
        let make = || dual(&a, &b, |s| {
            for i in 0..2 {
                cpu(s, i).r[..3].copy_from_slice(&[LOCK_WORD, LOCK_WORD + 16, LOCK_WORD + 32]);
            }
        });
        reservation_splits(make, splits);
    }

    #[test]
    fn pwm_random_configs_batch_match_step_one(
        slice in 0u32..12, top in 3u32..24, cc in proptest::prelude::any::<u32>(),
        div_int in 2u32..5, frac in 0u32..16, phase in proptest::prelude::any::<bool>(),
        inv in 0u32..4, bank in 0u32..2, route_b in proptest::prelude::any::<bool>(),
        alias in proptest::prelude::any::<bool>()
    ) {
        let make = || {
            let mut sys = parked_loop();
            let pin = if slice < 8 {
                slice * 2 + if alias { 16 } else { 0 }
            } else {
                32 + (slice - 8) * 2 + if alias { 8 } else { 0 }
            } + route_b as u32;
            route_pad(&mut sys.periph,pin,4);
            let off = slice * 0x14;
            let pwm = sys.periph.pwm_mut();
            pwm.write(off + 4, div_int * 16 + frac);
            pwm.write(off + 0x0c, cc);
            pwm.write(off + 0x10, top);
            pwm.write(off, 1 | ((phase as u32) << 1) | (inv << 2));
            pwm.write(if bank == 0 { 0xf8 } else { 0x104 }, 1 << slice);
            sys
        };
        let mut reference = make();
        for target in [17, 65, 257, 600] {
            while reference.current_tick().0 < target { reference.step_one(); }
            let mut candidate = make();
            candidate.run_until(Tick(target));
            assert_same(&reference, &candidate, &format!("random PWM tick {target}"));
            proptest::prop_assert!(candidate.batched_ticks() > 0);
        }
    }
}

const ALU_LOOP: [u16; 13] = [
    0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401,
    0xe7f2,
];

fn block_case(make: impl Fn() -> Rp2350System, ticks: u64) -> Rp2350System {
    let s = checked_run(make, ticks);
    assert!(s.block_ticks() > 0);
    s
}

fn non_block_case(make: impl Fn() -> Rp2350System, ticks: u64) -> Rp2350System {
    let s = checked_run(make, ticks);
    assert_eq!(s.block_ticks(), 0);
    s
}

fn checked_run(make: impl Fn() -> Rp2350System, ticks: u64) -> Rp2350System {
    compare_ticks(&make, ticks, true);
    let mut probe = make();
    probe.run_until(Tick(ticks));
    assert!(!probe.is_halted());
    probe
}

#[test]
fn blocks_chain_capped_alu_and_deadlines() {
    let mut code = vec![0x3401; 48];
    code.extend([0x3501, 0xe7fd]);
    let make = || single(&code, |_| {});
    let mut s = block_case(make, 64);
    assert_eq!(s.block_ticks(), 62);
    assert_eq!(reg(&mut s, 0, 4), 48);
    assert_eq!(reg(&mut s, 0, 5), 8);
    for ticks in [9, 18, 19, 28, 34, 35, 45, 50, 51] {
        let mut s = make();
        s.run_until(Tick(ticks));
        assert_eq!(s.block_ticks(), ticks - 2);
    }
}

#[test]
fn blocks_chain_call_and_direct_return() {
    // The leaf returns to the ADD after BL via a direct backward branch.
    let code = [0xf000, 0xf802, 0x3401, 0xe7fb, 0x3501, 0xe7fb];
    let mut s = block_case(|| single(&code, |_| {}), 50);
    assert_eq!(s.block_ticks(), 48);
    assert_eq!(reg(&mut s, 0, 4), 10);
    assert_eq!(reg(&mut s, 0, 5), 10);
    assert_eq!(cpu(&mut s, 0).lr(), 0x2000_0005);
}

// Each non-leaf saves depth-1 in r4 across both calls. Leaves count in r7.
const CALL_TREE: [u16; 16] = [
    0x2003, 0xf000, 0xf801, 0xe7fb, 0xb908, 0x3701, 0x4770, 0xb570, 0x1e44, 0x4620, 0xf7ff, 0xfff8,
    0x4620, 0xf7ff, 0xfff5, 0xbd70,
];

#[test]
fn blocks_call_recursive_psp_frame() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    const PSP: u32 = 0x2003_0000;
    // Each call saves its depth in a local slot and reloads it after recursion.
    let code = [
        0x2003, 0xf000, 0xf801, 0xe7fb, 0xb510, 0xb082, 0x9001,
        0xb110, // The leaf skips the recursive call.
        0x3801, 0xf7ff, 0xfff9, 0x9c01, 0x4427, 0xb002, 0xbd10,
    ];
    for irq in [false, true] {
        let make = || {
            single(&code, |s| {
                cpu(s, 0).set_sp_process(PSP);
                cpu(s, 0).set_control(2);
                if irq {
                    s.scs0.systick_write(SYST_RVR, 15, 0);
                    s.scs0
                        .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
                    load(&[0x3501, 0x4770], 0x2000_0200, s);
                    vector(s, 15, 0x2000_0200);
                }
            })
        };
        let mut s = block_case(make, 80);
        assert!(reg(&mut s, 0, 7) >= 6);
        if irq {
            let mut interrupted = make();
            interrupted.run_until(Tick(17));
            assert_eq!(interrupted.scs0.vectactive(), 15);
            assert_eq!(cpu(&mut interrupted, 0).sp_process(), PSP - 3 * 16 - 32);
        } else {
            assert_eq!(s.block_ticks(), 78);
        }
    }
}

#[test]
fn blocks_call_recursive_tree_and_deadlines() {
    let make = || single(&CALL_TREE, |_| {});
    let mut s = block_case(make, 332);
    assert_eq!(reg(&mut s, 0, 7), 32);
    assert_eq!(s.block_ticks(), 330);
    for ticks in [8, 16, 19, 22, 25, 33, 82, 83, 84] {
        let mut s = make();
        s.run_until(Tick(ticks));
        assert_eq!(s.block_ticks(), ticks - 2);
    }
}

fn rearming_alarm(s: &mut Rp2350System, first_us: u32) {
    let mut handler = TIMER_REARM_HANDLER;
    handler[5] = 0x3302; // Two microseconds leave a quiet window before the next alarm.
    s.nvic0.write_reg(0x100, 1);
    s.periph.timer0.write(Tick(0), 0x40, 1);
    s.periph.timer0.write(Tick(0), 0x10, first_us);
    load(&handler, 0x2000_0200, s);
    vector(s, 16, 0x2000_0200);
}

#[test]
fn blocks_call_tree_irq_deadlines() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for reload in [5, 11, 23, 37] {
        // Every period (RVR + 1) divides 456. Observe r3 before exception return restores it.
        let mut s = block_case(
            || {
                single(&CALL_TREE, |s| {
                    s.scs0.systick_write(SYST_RVR, reload, 0);
                    s.scs0
                        .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
                    load(&[0x3301, 0x4770], 0x2000_0200, s);
                    vector(s, 15, 0x2000_0200);
                })
            },
            457,
        );
        assert_eq!(s.scs0.vectactive(), 15);
        assert_eq!(reg(&mut s, 0, 3), 1);
        assert!((24..=44).contains(&reg(&mut s, 0, 7)));
    }

    let mut s = block_case(|| single(&CALL_TREE, |s| rearming_alarm(s, 1)), 560);
    assert_eq!(s.bus.sram().read32(0x2001_0000), Some(2));
    assert!((48..=56).contains(&reg(&mut s, 0, 7)));
}

#[test]
fn blocks_call_patch_return_site() {
    for leaf in [
        &[0x8008, 0x3001, 0x4770][..],
        &[0xb500, 0x8008, 0x3001, 0xbd00],
    ] {
        // Both leaves start at +10. Each return must see the latest ADDS immediate.
        let mut code = vec![0xf000, 0xf803, 0x3401, 0xe7fb, 0xbf00];
        code.extend_from_slice(leaf);
        let mut s = block_case(
            || {
                single(&code, |s| {
                    cpu(s, 0).r[..2].copy_from_slice(&[0x3501, 0x2000_0004]);
                })
            },
            120,
        );
        let calls = if leaf.len() == 3 { 20 } else { 17 };
        assert_eq!(reg(&mut s, 0, 4), 0);
        assert_eq!(reg(&mut s, 0, 5), calls * (calls + 1) / 2);
    }
}

#[test]
fn blocks_call_blx_alternating_targets() {
    let code = [
        0x4798, 0x4053, 0xe7fc, 0xbf00, 0x3401, 0x4770, 0x3501, 0x4770,
    ];
    let mut s = block_case(
        || {
            single(&code, |s| {
                cpu(s, 0).r[2..4].copy_from_slice(&[4, 0x2000_0009]);
            })
        },
        150,
    );
    assert_eq!(reg(&mut s, 0, 4), 15);
    assert_eq!(reg(&mut s, 0, 5), 15);
}

#[test]
fn blocks_chain_mpu_store() {
    use mimop_rp2350::scs::cfsr;
    let mut capped = vec![0x3401; 17];
    capped.extend([0x6008, 0xe7ec]);
    let callee = [
        0x3401, 0x3401, 0x3401, 0xf000, 0xf801, 0xe7f9, 0x3401, 0x6008, 0x4770,
    ];
    for (code, before_store) in [(capped.as_slice(), 17), (&callee, 4)] {
        for denied in [false, true] {
            let mut s = block_case(
                || {
                    single(code, |s| {
                        cpu(s, 0).r[..2].copy_from_slice(&[123, 0x2000_0100]);
                        mpu_region(
                            s,
                            0,
                            0x2000_0100,
                            0x2000_011f,
                            if denied { 2 } else { 1 },
                            true,
                        );
                        s.scs0.write(0xd24, 1 << 16);
                        fault_handler(s, 4);
                    })
                },
                60,
            );
            assert_eq!(s.scs0.cfsr() & cfsr::DACCVIOL != 0, denied);
            assert_eq!(
                s.bus.sram().read32(0x2000_0100),
                Some(if denied { 0 } else { 123 })
            );
            if denied {
                assert_eq!(reg(&mut s, 0, 4), before_store);
            } else {
                assert!(reg(&mut s, 0, 4) > before_store);
            }
        }
    }
}

#[test]
fn blocks_call_it_predicated_calls_and_returns() {
    // A skipped conditional return would fall through to the r6 increment.
    for leaf in [
        &[0x3501, 0xbf18, 0x4770, 0x3601, 0x4770][..],
        &[0xb500, 0x3501, 0xbf18, 0xbd00, 0x3601, 0xbd00],
    ] {
        let mut code = vec![
            0x2800, 0xbf08, 0xf000, 0xf804, 0x3401, 0xf080, 0x0001, 0xe7f7,
        ];
        code.extend_from_slice(leaf);
        let mut s = block_case(|| single(&code, |_| {}), 160);
        let loops = reg(&mut s, 0, 4);
        assert!(loops >= 18);
        assert_eq!(reg(&mut s, 0, 5), loops.div_ceil(2));
        assert_eq!(reg(&mut s, 0, 6), 0);
    }
}

#[test]
fn blocks_call_thread_high_targets() {
    use mimop_rp2350::scs::cfsr;
    // single() lacks RomFlash's Security Extension, so Handler-mode
    // 0xffff_ffa0..=0xffff_ffbf cannot trigger the non-secure return path.
    for bx in [0x4770, 0x4718] {
        let mut code = vec![0x3401; 17];
        code.push(bx);
        for target in [0xffff_fff9, 0xffff_fffd, 0xf000_0001, 0xe000_0001] {
            let mut s = block_case(
                || {
                    single(&code, |s| {
                        let c = cpu(s, 0);
                        if bx == 0x4770 {
                            c.reg.set_lr(target);
                        } else {
                            c.r[3] = target;
                        }
                        s.scs0.write(0xd24, 1 << 16);
                        fault_handler(s, 4);
                    })
                },
                40,
            );
            assert_eq!(reg(&mut s, 0, 4), 17);
            assert_eq!(s.scs0.cfsr(), cfsr::IACCVIOL);
            let sp = cpu(&mut s, 0).sp_main();
            assert_eq!(s.bus.sram().read32(sp + 24), Some(target & !1));
        }
    }
}

#[test]
fn blocks_call_even_stack_targets() {
    use mimop_rp2350::scs::cfsr;
    // Only the PC slot is even, so reading r4's slot as PC would miss INVSTATE.
    for (tail, stack) in [
        (&[0xbd00][..], &[0, 0x2000][..]),
        (&[0xe8bd, 0x8010], &[1, 0x2000, 0, 0x2000]),
    ] {
        let mut code = vec![0x3401; 17];
        code.extend_from_slice(tail);
        let mut s = block_case(
            || {
                single(&code, |s| {
                    load(stack, 0x2004_0000, s);
                    s.scs0.write(0xd24, 1 << 18);
                    fault_handler(s, 6);
                })
            },
            40,
        );
        assert_eq!(s.scs0.vectactive(), 6);
        assert_eq!(s.scs0.cfsr(), cfsr::INVSTATE);
        // INVSTATE must prevent partial LDM writeback before fault stacking.
        assert_eq!(reg(&mut s, 0, 4), 17);
        assert_eq!(cpu(&mut s, 0).sp_main(), 0x2003_ffe0);
    }
}

#[test]
fn blocks_call_wfi_after_return() {
    let code = [0xf000, 0xf802, 0xbf30, 0xe7fb, 0x3401, 0x4770];
    let mut s = block_case(|| single(&code, |s| rearming_alarm(s, 2)), 660);
    assert_eq!(s.bus.sram().read32(0x2001_0000), Some(2));
    assert_eq!(reg(&mut s, 0, 4), 3);
    assert!(s.is_wfi_sleeping(0));
}

#[test]
fn blocks_call_wide_and_process_stack() {
    for process in [false, true] {
        let mut code = vec![0xf000, 0xf801, 0xe7fc];
        if process {
            code.extend([0xb510, 0x3401, 0x3501, 0xbd10]);
        } else {
            code.extend([0xe92d, 0x47f0, 0x3401, 0x3701, 0xe8bd, 0x87f0]);
        }
        let mut s = block_case(
            || {
                single(&code, |s| {
                    let c = cpu(s, 0);
                    c.set_sp_process(0x2003_0000);
                    c.set_control(if process { 2 } else { 0 });
                })
            },
            60,
        );
        assert_eq!(s.block_ticks(), 58);
        assert_eq!(reg(&mut s, 0, 4), 0);
        let addr = if process { 0x2002_fffc } else { 0x2003_fffc };
        assert_eq!(s.bus.sram().read32(addr), Some(0x2000_0005));
    }
}

#[test]
fn blocks_call_blx_pointer() {
    let mut s = block_case(
        || {
            single(&[0x4798, 0x3401, 0xe7fc, 0x3501, 0x4770], |s| {
                cpu(s, 0).r[3] = 0x2000_0007;
            })
        },
        50,
    );
    assert_eq!(s.block_ticks(), 48);
    assert_eq!(reg(&mut s, 0, 5), 10);
    assert_eq!(cpu(&mut s, 0).lr(), 0x2000_0003);
}

#[test]
fn blocks_call_handler_exception_return() {
    for handler in [
        &[0x4676, 0xf000, 0xf802, 0x46b6, 0x4770, 0x3701, 0x4770][..],
        &[0xb510, 0xf000, 0xf801, 0xbd10, 0x3701, 0x4770],
    ] {
        let mut s = block_case(
            || {
                single(&[0xbf00, 0xbf30, 0xe7fe], |s| {
                    s.nvic0.write_reg(0x100, 1);
                    s.nvic0.write_reg(0x200, 1);
                    load(handler, 0x2000_0200, s);
                    vector(s, 16, 0x2000_0200);
                })
            },
            32,
        );
        assert!(s.is_wfi_sleeping(0));
        assert_eq!(reg(&mut s, 0, 7), 1);
        assert_eq!(cpu(&mut s, 0).sp_main(), 0x2004_0000);
        assert!(s.block_ticks() >= 4);
    }
}

#[test]
fn blocks_call_faults() {
    use mimop_rp2350::scs::cfsr;
    // A nine-word PUSH crosses the limit while the eight-word fault frame fits.
    for (tail, fault) in [
        (&[0xe92d, 0x40ff][..], cfsr::STKOF),
        (&[0x4718], cfsr::INVSTATE),
    ] {
        let mut code = vec![0x3401; 17];
        code.extend_from_slice(tail);
        let s = block_case(
            || {
                single(&code, |s| {
                    let c = cpu(s, 0);
                    c.r[3] = 0x2000_0000;
                    c.msplim = 0x2003_ffe0;
                    s.scs0.write(0xd24, 1 << 18);
                    load(&[0xbf30], 0x2000_0200, s);
                    vector(s, 6, 0x2000_0200);
                })
            },
            40,
        );
        assert_eq!(s.block_ticks(), 17);
        assert_ne!(s.scs0.cfsr() & fault, 0);
        assert!(s.is_wfi_sleeping(0));
    }
}

#[test]
fn blocks_call_pop_outside_sram() {
    let mut s = non_block_case(
        || {
            single(&[0xbc10, 0xbf30], |s| {
                s.load_flash_bytes(0x1000_0000, &123u32.to_le_bytes())
                    .unwrap();
                cpu(s, 0).set_sp_main(0x1000_0000);
            })
        },
        16,
    );
    assert_eq!(reg(&mut s, 0, 4), 123);
    assert_eq!(cpu(&mut s, 0).sp_main(), 0x1000_0004);
}

#[test]
fn blocks_call_push_rewrites_cached_successor() {
    // Enter at the ADD so PUSH rewrites a cached BL destination.
    let code = [0xb401, 0xbc02, 0xf000, 0xf800, 0x3401, 0xe7f9];
    let mut s = block_case(
        || {
            single(&code, |s| {
                let c = cpu(s, 0);
                c.set_pc(0x2000_0008);
                c.set_sp_main(0x2000_000c);
                c.r[0] = 0xe7f9_3403;
            })
        },
        22,
    );
    // Each overwrite ends the chain, even when the bytes already match.
    assert_eq!(s.block_ticks(), 15);
    assert_eq!(reg(&mut s, 0, 4), 13);
}

#[test]
fn blocks_chain_conditional_at_capacity() {
    // Both successors are outside the block, even though the target is nearby.
    let mut code = vec![0x3401; 14];
    code.extend([0x2800, 0xd000, 0x3501, 0x3601, 0xe7ec]);
    for value in [0, 1] {
        let mut s = block_case(|| single(&code, |s| cpu(s, 0).r[0] = value), 38);
        assert_eq!(s.block_ticks(), 36);
        assert_eq!(reg(&mut s, 0, 5), 2 * value);
        assert_eq!(reg(&mut s, 0, 6), 2);
    }
}

#[test]
fn blocks_chain_patch_helper_between_calls() {
    // BL helper, STRB, BL helper, spin. The helper adds to r4 and returns via LR.
    let code = [
        0xf000, 0xf804, 0x7008, 0xf000, 0xf801, 0xe7fe, 0x3401, 0x4770,
    ];
    let mut s = block_case(
        || {
            single(&code, |s| {
                cpu(s, 0).r[..2].copy_from_slice(&[3, 0x2000_000c])
            })
        },
        32,
    );
    assert_eq!(reg(&mut s, 0, 4), 4);
    assert_eq!(s.block_ticks(), 29); // The second BL runs on the ordinary bus.
}

#[test]
fn blocks_chain_store_after_alu_delay() {
    // The delay's bytes must stay protected after its final BNE falls through.
    let code = [0x3a01, 0xd1fd, 0x7008, 0x3501, 0xe7fe];
    let mut s = block_case(
        || {
            single(&code, |s| {
                cpu(s, 0).r[..3].copy_from_slice(&[3, 0x2000_0000, 5])
            })
        },
        32,
    );
    assert_eq!(s.block_ticks(), 29);
    assert_eq!(reg(&mut s, 0, 5), 1);
    assert_eq!(s.bus.sram().read8(0x2000_0000), Some(3));
}

#[test]
fn blocks_chain_store_at_hull_end() {
    // The checked range ends immediately after B, before comparison padding.
    let code = [0x3401, 0xf000, 0xf800, 0x7008, 0x3501, 0xe7f9];
    let mut s = block_case(
        || {
            single(&code, |s| {
                cpu(s, 0).r[..2].copy_from_slice(&[3, 0x2000_000c])
            })
        },
        64,
    );
    assert_eq!(s.block_ticks(), 62);
    assert_eq!(reg(&mut s, 0, 4), 13);
}

#[test]
fn blocks_chain_stores_into_earlier_alu_block() {
    // VLDR opens the FP context before the ALU block. The store cannot
    // affect the spin loop, so only the tick count exposes a missed stop.
    for store in [&[0x6008][..], &[0xc105], &[0xed81, 0x0a00]] {
        let mut code = vec![0xed93, 0x1a00, 0x3401, 0x3401, 0x3401, 0xf000, 0xf800];
        code.extend_from_slice(store);
        code.extend([0x3501, 0xe7fe]);
        let s = block_case(
            || {
                single(&code, |s| {
                    s.scs0.write(0xd88, 0x00f0_0000);
                    let c = cpu(s, 0);
                    c.r[..4].copy_from_slice(&[0x1234_5678, 0x2000_0004, 0, 0x2001_0000]);
                    c.s[0] = 0x1234_5678;
                })
            },
            32,
        );
        assert_eq!(s.bus.sram().read32(0x2000_0004), Some(0x1234_5678));
        assert_eq!(s.block_ticks(), 28, "{store:x?}");
    }
}

#[test]
fn blocks_chain_revalidate_cached_successor() {
    // Start in the leaf to cache its ADD before STRB changes the immediate.
    let code = [0x7008, 0xf000, 0xf800, 0x3401, 0xe7fa];
    let mut s = block_case(
        || {
            single(&code, |s| {
                let c = cpu(s, 0);
                c.set_pc(0x2000_0006);
                c.r[..2].copy_from_slice(&[3, 0x2000_0006]);
            })
        },
        20,
    );
    // Each overwrite ends the chain, even when the bytes already match.
    assert_eq!(s.block_ticks(), 12);
    assert_eq!(reg(&mut s, 0, 4), 13);
}

#[test]
fn blocks_chain_stop_on_current_code_store_or_mmio() {
    for (op, address) in [(0x7008, 0x2000_0022), (0x6808, 0x400b_200c)] {
        let mut code = vec![0x3401; 16];
        // The hull must grow to cover the second mixed block.
        code[0] = 0x6813; // LDR r3, [r2]
        code.extend([op, 0x3501, 0xe7fe]);
        let mut s = block_case(
            || {
                single(&code, |s| {
                    cpu(s, 0).r[..3].copy_from_slice(&[3, address, 0x2000_0100]);
                })
            },
            20,
        );
        assert_eq!(s.block_ticks(), if op == 0x7008 { 17 } else { 16 });
        assert_eq!(reg(&mut s, 0, 5), if op == 0x7008 { 3 } else { 1 });
    }
}

#[test]
fn blocks_mixed_alu_delay_and_control_flow() {
    // ADD, EOR.W, MUL, LSR.W, MOVW/T, UBFX, CLZ, UMULL, B.
    let mixed = [
        0x3001, 0xea81, 0x0203, 0x4348, 0xfa21, 0xf203, 0xf240, 0x017b, 0xf2c0, 0x0101, 0xf3c1,
        0x0245, 0xfab2, 0xf382, 0xfba1, 0x4502, 0xe7ee,
    ];
    block_case(|| single(&mixed, |_| {}), 48);
    let mut delay = block_case(
        || single(&[0x220a, 0x3a01, 0xd1fd, 0x3401, 0xe7fa], |_| {}),
        64,
    );
    assert_eq!(reg(&mut delay, 0, 4), 2);
    // IT EQ resets r0 every other lap. CBZ and CBNZ alternate which
    // increment is skipped, and BL returns via a non-block BX.
    let branches = [
        0x3001, 0x2802, 0xbf08, 0x2000, 0x3101, 0xb100, 0x3201, 0xb900, 0x3301, 0xf000, 0xf801,
        0xe7f3, 0x3401, 0x4770,
    ];
    let mut s = block_case(|| single(&branches, |_| {}), 64);
    assert!(reg(&mut s, 0, 2) > 0 && reg(&mut s, 0, 3) > 0 && reg(&mut s, 0, 4) > 0);
    compare_every_tick_n(dual_core_loop, 64);
    let mut dual = dual_core_loop();
    dual.run_until(Tick(64));
    assert!(dual.fused_dual_ticks() > 0);
    assert!(dual.dual_quantum_ticks() > 0);
    assert_eq!(dual.block_ticks(), dual.dual_quantum_ticks());
}

fn assert_long_block_run(make: impl Fn() -> Rp2350System, ticks: u64) {
    let mut reference = make();
    let mut candidate = make();
    for _ in 0..ticks {
        reference.step_one();
    }
    candidate.run_until(Tick(ticks));
    assert_same(&reference, &candidate, "long block window");
    assert!(candidate.block_ticks() > 0);
}

#[test]
fn blocks_find_power_of_two_loops_from_every_phase() {
    for len in [2, 4, 8, 16] {
        let mut code = vec![0x3401; len];
        code[len - 1] = 0xe7ff - len as u16;
        for phase in 0..len {
            assert_long_block_run(
                || single(&code, |s| cpu(s, 0).set_pc(0x2000_0000 + phase as u32 * 2)),
                1024,
            );
        }
    }
}

#[test]
fn blocks_resume_each_phase_after_a_deadline() {
    for first in [0x3401, 0x6808] {
        let code = [first, 0x3201, 0x3301, 0xe7fb];
        for deadline in 16..20 {
            let make = || single(&code, |s| cpu(s, 0).r[1] = 0x2000_0100);
            let mut reference = make();
            for _ in 0..deadline {
                reference.step_one();
            }
            for tick in deadline + 1..=deadline + 20 {
                reference.step_one();
                let mut s = make();
                s.run_until(Tick(deadline));
                let before = s.block_ticks();
                s.run_until(Tick(tick));
                assert_same(&reference, &s, "resumed lap");
                if tick == deadline + 20 {
                    assert!(s.block_ticks() - before >= 18);
                }
            }
        }
    }
}

#[test]
fn blocks_resume_protects_the_head_before_the_back_edge() {
    // STRB in the suffix rewrites the skipped ADD before the first full lap.
    let mut s = block_case(
        || {
            single(&[0x3401, 0x7008, 0x3501, 0x3601, 0xe7fa], |s| {
                let c = cpu(s, 0);
                c.set_pc(0x2000_0002);
                c.r[..2].copy_from_slice(&[3, 0x2000_0000]);
            })
        },
        6,
    );
    assert_eq!(s.block_ticks(), 1);
    assert_eq!(reg(&mut s, 0, 4), 3);
}

#[test]
fn blocks_keep_the_suffix_at_a_wide_instruction_halfword() {
    // The second half of MOVW decodes independently as ADDS r4, #1.
    let mut s = block_case(
        || {
            single(&[0xf240, 0x3401, 0x3501, 0xe7fb], |s| {
                cpu(s, 0).set_pc(0x2000_0002);
            })
        },
        32,
    );
    assert!(s.block_ticks() >= 30);
    assert_eq!(reg(&mut s, 0, 5), 11);
}

#[test]
fn blocks_scale_with_alternating_fp_results() {
    for (mov, src, skip) in [(0xeef5, 0x7a00, 0xdd01), (0xeef0, 0x7a46, 0xbfc8)] {
        let scale = [
            0xecb0, 0x7a01, mov, src, 0xeee7, 0x7a00, 0xeef4, 0x7ae6, 0xeef1, 0xfa10, skip, 0xee77,
            0x7ae5, 0x4298, 0xed40, 0x7a01, 0xd1ee,
        ];
        let make = || {
            single(&scale, |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                load(&[0, 0, 0, 0x4000].repeat(8), 0x2000_0100, s);
                let c = cpu(s, 0);
                c.r[0] = 0x2000_0100;
                c.r[3] = 0x2000_0140;
                c.s[12] = 0.25f32.to_bits();
                for i in [0, 11, 13] {
                    c.s[i] = 1f32.to_bits();
                }
            })
        };
        let s = block_case(make, 76);
        assert_eq!(s.block_ticks(), 73);
        let ram = s.bus.sram().as_slice();
        assert_eq!(&ram[0x100..0x104], &0.25f32.to_le_bytes());
        assert_eq!(&ram[0x104..0x108], &1.25f32.to_le_bytes());
    }
}

#[test]
fn blocks_reenter_delay_after_it_groups_and_a_short_call() {
    // FreeRTOS fp_task shape. The IT groups fill a 16-instruction prefix,
    // then B and BL reach the helper and BX LR returns within the chain.
    let code = [
        0xf000, 0xf81e, 0x1b43, 0x2b05, 0xd900, 0xe7fe, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401,
        0x2014, 0x3801, 0xd1fd, // SUBS / BNE delay
        0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0x3401, 0xbf18, 0x3301, 0x3401, 0xbf1c,
        0x3301, 0x3301, 0x3401, 0x3401, 0x3401, 0x3401, 0xe7df, 0x2000, 0x2100, 0x4770,
    ];
    let s = block_case(
        || {
            single(&code, |s| {
                let c = cpu(s, 0);
                c.set_pc(0x2000_0018);
                c.r[0] = 20;
            })
        },
        40 + 31 + 40 + 2,
    );
    assert_eq!(s.block_ticks(), 40 + 31 + 40);
}

#[test]
fn blocks_countdown_systick_matches_step_one() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    // blink_sio delay with a handler that preserves the interrupted r2 in r5.
    let make = || {
        single(&[0xf240, 0x02c8, 0x3a01, 0xd1fd, 0x3401, 0xe7f9], |s| {
            s.scs0.systick_write(SYST_RVR, 255, 0);
            s.scs0
                .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
            load(&[0x4615, 0x4770], 0x2000_0200, s);
            vector(s, 15, 0x2000_0200);
        })
    };
    let mut s = block_case(make, 420);
    assert!((1..200).contains(&reg(&mut s, 0, 5)));
    assert_eq!(reg(&mut s, 0, 4), 1);
}

#[test]
fn blocks_it_systick_resumes_mid_group() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    // The first 32-tick period ends four instructions into a seven-tick loop.
    let make = || {
        single(
            &[0x4058, 0xbf0b, 0x3101, 0x3201, 0x3401, 0x3501, 0xe7f8],
            |s| {
                cpu(s, 0).r[3] = 1;
                s.scs0.systick_write(SYST_RVR, 31, 0);
                s.scs0
                    .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
                load(&[0x3601, 0x4770], 0x2000_0200, s);
                vector(s, 15, 0x2000_0200);
            },
        )
    };
    block_case(make, 128);
    let mut s = make();
    s.run_until(Tick(32));
    assert_eq!(s.scs0.vectactive(), 15);
    s.run_until(Tick(34));
    assert_eq!(s.scs0.vectactive(), 0);
    assert_eq!(cpu(&mut s, 0).it_state, 0x0c);
}

#[test]
fn blocks_it_budgets_and_entry_phases() {
    // EORS alternates EQ. Narrow MOV and ADD preserve flags in IT, CMP changes them.
    for code in [
        &[0x4058, 0xbf0c, 0x2101, 0x3201, 0xe7fa][..],
        &[0x4058, 0xbf07, 0x3101, 0x2201, 0x2400, 0x3501, 0xe7f8],
        &[0x4058, 0xbf04, 0x2801, 0x3101, 0xe7fa],
        // CBNZ skips IT EQ and enters its body unconditionally.
        &[0x4058, 0xb900, 0xbf08, 0x3101, 0xe7fa],
    ] {
        for phase in 0..code.len() {
            let make = || {
                single(code, |s| {
                    let c = cpu(s, 0);
                    c.r[3] = 1;
                    c.set_pc(0x2000_0000 + 2 * phase as u32);
                })
            };
            block_case(make, 32);
            assert_long_block_run(make, 1024);
        }
    }
}

#[test]
fn blocks_it_memory_and_mmio() {
    for (op, address) in [
        (0x6008, 0x2000_0100),
        (0x6808, 0x2000_0100),
        (0x6808, 0x5000_000c),
        (0x6008, 0x5020_0010),
    ] {
        for cond in [0, 1] {
            let make = || {
                single(&[0x2a00, 0xbf08, op, 0x3401, 0xe7fa], |s| {
                    load(&[42, 0], 0x2000_0100, s);
                    cpu(s, 0).r[..3].copy_from_slice(&[7, address, cond]);
                })
            };
            let mut s = block_case(make, 32);
            let prefix = s.block_ticks();
            s.run_until(Tick(1024));
            if address >= 0x5000_0000 && cond == 0 {
                // Retries can retire a short prefix before the predicated MMIO access.
                assert!(s.block_ticks() > prefix);
                assert_eq!(s.block_ticks(), if op == 0x6808 { 16 } else { 25 });
            } else {
                assert!(s.block_ticks() > 900);
            }
        }
    }
}

#[test]
fn blocks_it_store_rewrites_mask_or_next_instruction() {
    // Change ITT EQ to ITE EQ, or change the following ADD before it retires.
    for (offset, value) in [(2, 0x0c), (6, 5)] {
        block_case(
            || {
                single(&[0x2a00, 0xbf04, 0x7008, 0x3401, 0xe7fa], |s| {
                    cpu(s, 0).r[..2].copy_from_slice(&[value, 0x2000_0000 + offset]);
                })
            },
            36,
        );
    }
}

#[test]
fn blocks_internal_branch_budgets_and_phases() {
    // The last three laps skip both adds. Sweep deadlines across both paths and the exit.
    let code = [0x2803, 0xdd01, 0x3101, 0x3201, 0x3801, 0xd1f9, 0x3301];
    let mut s = block_case(|| single(&code, |s| cpu(s, 0).r[0] = 8), 43);
    assert_eq!(reg(&mut s, 0, 1), 5);
    assert_eq!(reg(&mut s, 0, 3), 1);

    // EORS alternates which increment runs. Each CBZ target is another entry point.
    let code = [0x4058, 0xb100, 0x3101, 0xb900, 0x3201, 0xe7f9];
    for phase in 0..code.len() {
        let make = || {
            single(&code, |s| {
                cpu(s, 0).r[3] = 1;
                cpu(s, 0).set_pc(0x2000_0000 + phase as u32 * 2);
            })
        };
        let s = block_case(make, 32);
        assert_eq!(s.block_ticks(), 30);
        assert_long_block_run(make, 1024);
    }
}

#[test]
fn blocks_store_into_internal_branch_or_skipped_add() {
    // STRB either extends the CBZ skip or changes the ADD seen on the next lap.
    for (offset, value) in [(2, 0x0a), (4, 5)] {
        block_case(
            || {
                single(&[0x7008, 0xb102, 0x3401, 0x3501, 0x405a, 0xe7f9], |s| {
                    cpu(s, 0).r[..4].copy_from_slice(&[value, 0x2000_0000 + offset, 0, 1]);
                })
            },
            36,
        );
    }
}

#[test]
fn blocks_self_loop_budgets() {
    for code in [vec![0x3a01, 0xd1fd], vec![0xf240, 0x017b, 0x3a01, 0xd1fb]] {
        let mut s = block_case(|| single(&code, |s| cpu(s, 0).r[2] = 1000), 48);
        assert_eq!(s.block_ticks(), 46); // One quiet tail and the scheduler’s final tick.
        assert_eq!(reg(&mut s, 0, 2), if code.len() == 2 { 976 } else { 984 });
    }
}

#[test]
fn blocks_run_straight_line_and_sram_loops() {
    let mut s = block_case(|| single(&[0x3401; 48], |_| {}), 48);
    assert_eq!(s.block_ticks(), 46);
    assert_eq!(reg(&mut s, 0, 4), 48);
    for op in [0x6808, 0x6008] {
        let mut s = block_case(
            || {
                single(&[0x3401, 0x3401, op, 0xe7fb], |s| {
                    cpu(s, 0).r[1] = 0x2000_0100
                })
            },
            48,
        );
        assert_eq!(reg(&mut s, 0, 4), 24);
        assert!(s.fused_ticks() > 0);
    }
}

#[test]
fn blocks_copy_and_scalar_transfers() {
    // LDMIA r1!, {r3-r6}, STMIA r0!, {r3-r6}, SUBS, BNE.
    let copy = || {
        single(&[0xc978, 0xc078, 0x3a01, 0xd1fb], |s| {
            cpu(s, 0).r[..3].copy_from_slice(&[0x2000_0100, 0x2000_0400, 16]);
            load(&(0..128).collect::<Vec<_>>(), 0x2000_0400, s);
        })
    };
    let s = block_case(copy, 64);
    let mem = s.bus.sram().as_slice();
    assert_eq!(&mem[0x100..0x200], &mem[0x400..0x500]);
    for code in [
        &[
            0x6008, 0x680a, 0x7008, 0x780b, 0x8008, 0x880c, 0x570d, 0x5f0e, 0xe7f7,
        ][..],
        &[0xe9c1, 0x2300, 0xe9d1, 0x4500, 0xe7fb],
        &[0x483f, 0xe7fd],
    ] {
        block_case(
            || {
                single(code, |s| {
                    load(&[0xabcd, 0xef01], 0x2000_0100, s);
                    cpu(s, 0).r[..4].copy_from_slice(&[0x9876_fedc, 0x2000_0100, 17, 23]);
                })
            },
            32,
        );
    }
}

#[test]
fn blocks_unaligned_and_sram_end() {
    for op in [0x6008, 0x6808, 0xc10c, 0xc90c] {
        let s = block_case(
            || {
                single(&[0x3401, op, 0xe7fc], |s| {
                    let ram = s.bus.sram();
                    let end = ram.base() + ram.size() as u32;
                    cpu(s, 0).r[..4].copy_from_slice(&[
                        123,
                        end - if op < 0xc000 { 2 } else { 4 },
                        42,
                        43,
                    ]);
                    fault_handler(s, 3);
                })
            },
            12,
        );
        assert_ne!(s.scs0.cfsr(), 0);
        assert_eq!(s.bus.sram().as_slice().last_chunk::<4>().unwrap(), &[0; 4]);
    }
    let make = || {
        single(&[0x6008, 0x680a, 0xe7fc], |s| {
            cpu(s, 0).r[..2].copy_from_slice(&[0x8765_4321, 0x2000_0101]);
        })
    };
    for n in 4..=7 {
        let s = checked_run(make, n);
        assert_eq!(s.block_ticks(), if n > 5 { n - 2 } else { 0 });
    }
    assert_long_block_run(make, 1024);
}

#[test]
fn blocks_store_to_each_encoding_and_padding() {
    // STRB changes ADD immediates, its own Rt, or the branch displacement.
    for (offset, value) in [(0, 3), (2, 0x0a), (4, 5), (6, 0xfe), (8, 9)] {
        let s = block_case(
            || {
                single(&[0x3401, 0x7008, 0x3501, 0xe7fb], |s| {
                    cpu(s, 0).r[..3].copy_from_slice(&[value, 0x2000_0000 + offset, 0x0a]);
                })
            },
            24,
        );
        if offset == 8 {
            assert_eq!(s.block_ticks(), 22);
        }
    }
    // The validation word includes two padding bytes beyond the back edge.
    let s = block_case(
        || {
            single(&[0x7008, 0x3501, 0xe7fc], |s| {
                cpu(s, 0).r[..2].copy_from_slice(&[9, 0x2000_0006]);
            })
        },
        24,
    );
    assert_eq!(s.block_ticks(), 22);
    // Only the last byte of the split store overlaps the first ADD.
    block_case(
        || {
            single(&[], |s| {
                load(&[0x3401, 0x6008, 0x3501, 0xe7fb], 0x2000_0004, s);
                let c = cpu(s, 0);
                c.set_pc(0x2000_0004);
                c.r[..2].copy_from_slice(&[0x0300_0000, 0x2000_0001]);
            })
        },
        24,
    );
    // Both words replace live instructions, including the next ADD.
    for store in [&[0xc10c][..], &[0xe9c1, 0x2300]] {
        let mut code = store.to_vec();
        if code.len() == 1 {
            code.push(0x3908);
        }
        code.extend([0x3401, 0x3501, 0x3601, 0xe7f9]);
        block_case(
            || {
                single(&code, |s| {
                    cpu(s, 0).r[1..4].copy_from_slice(&[0x2000_0004, 0x3503_3402, 0xe7f9_3604]);
                })
            },
            24,
        );
    }
}

#[test]
fn blocks_back_off_outside_sram() {
    for (op, address) in [
        (0x6808, 0x400b_200c),
        (0x6008, 0xd000_0028),
        (0x6808, 0x1000_0000),
    ] {
        for phase in [0, 2] {
            let make = || {
                single(&[0x3401, op, 0xe7fc], |s| {
                    let c = cpu(s, 0);
                    c.set_pc(0x2000_0000 + phase);
                    c.r[..2].copy_from_slice(&[1, address]);
                })
            };
            let mut s = checked_run(make, 48);
            s.run_until(Tick(2048));
            assert!(s.block_ticks() < 16);
            assert!(s.fused_ticks() > 1000);
        }
    }
}

#[test]
fn blocks_mpu_store() {
    for denied in [false, true] {
        let s = block_case(
            || {
                single(&[0x3401, 0x6008, 0xe7fc], |s| {
                    cpu(s, 0).r[..2].copy_from_slice(&[123, 0x2000_0100]);
                    mpu_region(
                        s,
                        0,
                        0x2000_0100,
                        0x2000_011f,
                        if denied { 2 } else { 1 },
                        true,
                    );
                    s.scs0.write(0xd24, 1 << 16);
                    fault_handler(s, 4);
                })
            },
            16,
        );
        assert_eq!(
            s.scs0.cfsr() & mimop_rp2350::scs::cfsr::DACCVIOL != 0,
            denied
        );
        assert_eq!(s.bus.sram().as_slice()[0x100], if denied { 0 } else { 123 });
    }
}

#[test]
fn blocks_unprivileged_store_keeps_mpu_override() {
    // STRT must fault even though the executing context itself can write.
    let s = block_case(
        || {
            single(&[0x3401, 0xf841, 0x0e00, 0xe7fb], |s| {
                cpu(s, 0).r[..2].copy_from_slice(&[123, 0x2000_0100]);
                mpu_region(s, 0, 0x2000_0100, 0x2000_011f, 0, true);
                s.scs0.write(0xd24, 1 << 16);
                vector(s, 4, 0x2000_0200);
            })
        },
        12,
    );
    // One ADD before the fault, then the zero-filled handler runs as a block.
    assert_eq!(s.block_ticks(), 1 + 8);
    assert_ne!(s.scs0.cfsr() & mimop_rp2350::scs::cfsr::DACCVIOL, 0);
}

#[test]
fn blocks_vfp_store_into_running_block() {
    // The first word changes the ADD immediate. At +4 even an identical
    // store must end the run, while +8 is outside the live instructions.
    for (op, operand, offset, low, high, ticks) in [
        (0xed81, 0x0a00, 0, 0xed81_3403, 0, 19),
        (0xed81, 0x0a00, 4, 0xe7fb_0a00, 0, 19),
        (0xed81, 0x0a00, 4, 0xe7fe_0a00, 0, 28),
        (0xed81, 0x0a00, 8, 0x1234_5678, 0, 29),
        (0xec81, 0x0a02, 0, 0xec81_3403, 0xe7fb_0a02, 19),
        (0xed81, 0x0b00, 0, 0xed81_3403, 0xe7fb_0b00, 19),
    ] {
        let mut s = block_case(
            || {
                // VLDR s2 opens the FP context. BL ends the prologue so the
                // first code-changing store is eligible for block execution.
                single(
                    &[0xed92, 0x1a00, 0xf000, 0xf800, 0x3401, op, operand, 0xe7fb],
                    |s| {
                        s.scs0.write(0xd88, 0x00f0_0000);
                        let c = cpu(s, 0);
                        c.r[1..3].copy_from_slice(&[0x2000_0008 + offset, 0x2001_0000]);
                        c.s[..2].copy_from_slice(&[low, high]);
                    },
                )
            },
            32,
        );
        assert_eq!(s.block_ticks(), ticks, "{op:x} {operand:x} +{offset}");
        assert_eq!(s.bus.sram().read32(0x2000_0008 + offset), Some(low));
        if offset == 0 {
            assert_eq!(reg(&mut s, 0, 4), 28);
        }
    }
}

#[test]
fn blocks_memory_loop_irq_and_wfi() {
    for (alarm, twice) in [(2, false), (3, false), (5, false), (2, true)] {
        let make = || {
            single(&[0x6808, 0x3401, 0x2800, 0xd0fb, 0xbf30, 0xe7fe], |s| {
                cpu(s, 0).r[1] = 0x2001_0000;
                s.nvic0.write_reg(0x100, 1);
                s.periph.timer0.write(Tick(0), 0x40, 1);
                s.periph.timer0.write(Tick(0), 0x10, alarm);
                if twice {
                    // r5 survives exception return. Only the first IRQ rearms
                    // ALARM0 for 5 us, leaving the poll live across the return.
                    let c = cpu(s, 0);
                    c.r[2..4].copy_from_slice(&[1, 0x400b_003c]);
                    c.r[6..8].copy_from_slice(&[5, 0x400b_0010]);
                    load(
                        &[
                            0x601a, 0x3501, 0x2d01, 0xd101, 0x603e, 0x4770, 0x600a, 0x4770,
                        ],
                        0x2000_0200,
                        s,
                    );
                } else {
                    load(&TIMER_IRQ_HANDLER, 0x2000_0200, s);
                }
                vector(s, 16, 0x2000_0200);
            })
        };
        let mut s = block_case(make, 1200);
        assert_eq!(s.bus.sram().read32(0x2001_0000), Some(1));
        assert!(s.is_wfi_sleeping(0));
        assert!(s.block_ticks() > 100, "{alarm} {twice}");
        if twice {
            assert_eq!(reg(&mut s, 0, 5), 2);
            // More block ticks than fit before the first interrupt.
            assert!(s.block_ticks() > 2 * 150);
        }
        assert_long_block_run(make, 4096);
    }
}

#[test]
fn blocks_alignment_fault_inside_mixed_block() {
    use mimop_rp2350::scs::cfsr;
    for transfer in [
        &[0xc90c][..],
        &[0xc10c],
        &[0xe9d1, 0x2300],
        &[0xe9c1, 0x2300],
    ] {
        // A halving stride of 16, 8, 4, 2 preserves alignment for four
        // transfers, including the implicit LDM/STM writeback.
        let mut code = vec![0x3401];
        code.extend_from_slice(transfer);
        code.extend([0x4429, 0x086d]);
        code.push(0xe7fe - code.len() as u16);
        for (base, attempts) in [(0x2001_0000, 5), (0x2001_0001, 1)] {
            let make = || {
                single(&code, |s| {
                    let c = cpu(s, 0);
                    c.r[1] = base;
                    c.r[5] = 16;
                    s.scs0.write(0xd14, 0);
                    s.scs0.write(0xd24, 1 << 18);
                    // A sleeping handler keeps block_ticks to the faulting loop.
                    load(&[0xbf30, 0xe7fd], 0x2000_0200, s);
                    vector(s, 6, 0x2000_0200);
                })
            };
            let mut s = block_case(make, 48);
            assert_ne!(s.scs0.cfsr() & cfsr::UNALIGNED, 0);
            assert!(s.is_wfi_sleeping(0));
            assert_eq!(reg(&mut s, 0, 4), attempts);
            // The fault is taken inside the block, after its first ADD.
            assert_eq!(
                s.block_ticks(),
                5 * u64::from(attempts - 1) + 1,
                "{transfer:x?}"
            );
        }
    }
}

#[test]
fn blocks_exclusive_and_barrier_prefixes() {
    for code in [
        &[0x6808, 0xe851, 0x2f00, 0x6018, 0xe7fa][..],
        &[0x6008, 0xf3bf, 0x8f5f, 0x3401, 0xe7fa],
        &[0x6008, 0xf3bf, 0x8f4f, 0x3401, 0xe7fa],
        &[0x6008, 0xf3bf, 0x8f6f, 0x3401, 0xe7fa],
    ] {
        checked_run(
            || {
                single(code, |s| {
                    cpu(s, 0).r[..4].copy_from_slice(&[42, 0x2000_0100, 0, 0x2000_0200]);
                    load(&[7, 0], 0x2000_0100, s);
                })
            },
            48,
        );
    }
}

#[test]
fn blocks_ready_fp_stores() {
    for (load_op, store_op, count) in [(0xed91, 0xed82, 0x0a00), (0xec91, 0xec82, 0x0a02)] {
        let s = block_case(
            || {
                single(&[load_op, count, store_op, count, 0xe7fa], |s| {
                    s.scs0.write(0xd88, 0x00f0_0000);
                    cpu(s, 0).r[1..3].copy_from_slice(&[0x2000_0100, 0x2000_0200]);
                    load(&[1, 2, 3, 4], 0x2000_0100, s);
                })
            },
            32,
        );
        assert_eq!(s.block_ticks(), 29);
        let mem = s.bus.sram().as_slice();
        let len = if count == 0x0a00 { 4 } else { 8 };
        assert_eq!(&mem[0x100..0x100 + len], &mem[0x200..0x200 + len]);
    }
}

#[test]
fn blocks_ready_fp_and_nocp() {
    // VLDMIA twice, CMP, VFMA, BNE. The first load opens the context.
    let dot = [
        0xecb3, 0x7a01, 0xecf2, 0x7a01, 0x428b, 0xeea7, 0x0a27, 0xd1f7,
    ];
    for enabled in [false, true] {
        let make = || {
            single(&dot, |s| {
                cpu(s, 0).r[1..4].copy_from_slice(&[0x2000_0140, 0x2000_0100, 0x2000_0100]);
                load(&[0x0001, 0x3f80].repeat(16), 0x2000_0100, s);
                if enabled {
                    s.scs0.write(0xd88, 0x00f0_0000);
                }
                s.scs0.write(0xf3c, 1 << 22);
                s.scs0.write(0xd24, 1 << 18);
                vector(s, 6, 0x2000_0200);
            })
        };
        if enabled {
            let mut s = block_case(make, 80);
            assert_eq!(s.block_ticks(), 77);
            assert_eq!(cpu(&mut s, 0).fpscr & ((3 << 22) | 16), (1 << 22) | 16);
        } else {
            // Only the zero-filled handler is runnable with CP10 disabled.
            let s = block_case(make, 12);
            assert_eq!(s.block_ticks(), 8);
            assert_ne!(s.scs0.cfsr() & mimop_rp2350::scs::cfsr::NOCP, 0);
        }
    }
    // VCMP, VMRS APSR_nzcv, BNE.
    let s = block_case(
        || {
            single(&[0xeeb4, 0x0a60, 0xeef1, 0xfa10, 0xd1fa], |s| {
                s.scs0.write(0xd88, 0x00f0_0000);
                cpu(s, 0).s[1] = 1f32.to_bits();
            })
        },
        32,
    );
    assert_eq!(s.block_ticks(), 29);
}

#[test]
fn blocks_memory_across_pio_dma_slots() {
    for offset in [0x100, 2] {
        let make = || {
            let mut s = dma_case(0x5020_0020, 0x2000_0000 + offset, 1, 1, 4);
            load(&[0x6808, 0x3401, 0x3501, 0xe7fb], 0x2000_0000, &mut s);
            load(&[7, 0], 0x2000_0100, &mut s);
            cpu(&mut s, 0).r[1] = 0x2000_0100;
            arm_pio(&mut s.periph.pio0, &[0x8020], 9, 25, Tick(0));
            s
        };
        // The initial one-tick DMA slot leaves a probe countdown across PIO periods.
        let mut s = block_case(make, 160);
        assert_eq!(reg(&mut s, 0, 0), if offset == 2 { 7 } else { 0 });
        assert_long_block_run(make, 512);
    }
}

#[test]
fn blocks_idle_windows() {
    let mut reference = parked_loop();
    let mut s = parked_loop();
    for end in [4096, 8192] {
        while reference.current_tick().0 < end {
            reference.step_one();
        }
        let before = s.block_ticks();
        s.run_until(Tick(end));
        assert_same(&reference, &s, "idle window");
        assert_eq!(s.block_ticks() - before, 4094);
    }
    let s = block_case(
        || {
            let mut s = pio_loop();
            arm_pio(
                &mut s.periph.pio0,
                &[0xe081, 0xe001, 0xe000],
                2,
                25,
                Tick(0),
            );
            s
        },
        128,
    );
    assert_eq!(s.fused_ticks(), 127);
}

#[test]
fn blocks_enter_after_fallthrough_and_resume_at_window_start() {
    let mut s = block_case(|| single(&[0x2101, 0x3401, 0xe7fd], |_| {}), 33);
    assert_eq!(s.block_ticks(), 31);
    let mut reference = single(&[0x2101, 0x3401, 0xe7fd], |_| {});
    for _ in 0..65 {
        reference.step_one();
    }
    let before = s.block_ticks();
    s.run_until(Tick(65));
    assert_same(&reference, &s, "resume on back edge");
    assert_eq!(s.block_ticks() - before, 30);
}

#[test]
fn blocks_exit_into_a_second_loop() {
    let mut s = block_case(
        || single(&[0x3801, 0xd1fd, 0x3401, 0xe7fd], |s| cpu(s, 0).r[0] = 3),
        32,
    );
    assert_eq!(s.block_ticks(), 30);
    assert_eq!(reg(&mut s, 0, 4), 13);
}

#[test]
fn blocks_chain_inner_loop_with_load_and_store() {
    let mut s = block_case(
        || {
            single(&[0x6808, 0x2202, 0x3a01, 0xd1fd, 0x6008, 0xe7f9], |s| {
                cpu(s, 0).r[1] = 0x2000_0100
            })
        },
        33,
    );
    assert_eq!(s.block_ticks(), 31);
    assert_eq!(reg(&mut s, 0, 2), 0);
}

#[test]
fn blocks_resume_after_pio_tx_dma_slots() {
    for first in [0x4348, 0x6828] {
        let s = block_case(
            || {
                let mut s = dma_case(0x2000_0100, 0x5020_0010, 80, 2, 0);
                // Each slot shifts the entry phase for both MULS and LDR heads.
                load(
                    &[first, 0x4050, 0x08c3, 0x4058, 0x3c01, 0xd1f9],
                    0x2000_0000,
                    &mut s,
                );
                cpu(&mut s, 0).r[..5].copy_from_slice(&[7, 13, 0x12345678, 0, 1000]);
                cpu(&mut s, 0).r[5] = 0x2000_0100;
                arm_pio(&mut s.periph.pio0, &[0x80a0], 19, 25, Tick(0));
                s
            },
            380,
        );
        assert!(s.block_ticks() > 380 * 2 / 3, "{}", s.block_ticks());
        assert_eq!(s.periph.pio0.sm[0].osr, 0x1234_5678);
    }
}

#[test]
fn blocks_run_with_lazy_pwm() {
    let s = block_case(
        || {
            single(&ALU_LOOP, |s| {
                let pwm = s.periph.pwm_mut();
                pwm.write(4, 2 << 4);
                pwm.write(0x10, 0xffff);
                pwm.write(0, 1);
            })
        },
        96,
    );
    assert_eq!(s.periph.pwm().read(8), 48);
}

#[test]
fn blocks_revalidate_movw_second_halfword_on_resume() {
    let make = || single(&[0xf240, 0x0101, 0x3401, 0xe7fb], |_| {});
    // At tick 26 the PC is on the branch, after the modified instruction.
    let rewrite = |s: &mut Rp2350System| {
        assert_eq!(reg(s, 0, 1), 1);
        load(&[0x0107], 0x2000_0002, s);
    };
    compare_block_host_action(make, rewrite, true);
    let mut s = block_case(make, 26);
    rewrite(&mut s);
    s.run_until(Tick(28));
    assert_eq!(reg(&mut s, 0, 1), 7);
}

#[test]
fn blocks_self_loop_pio_paced_dma() {
    // PUSH at tick 9 releases DMA at tick 10, midway through lap three.
    // Replacing ADD with LSLS r0,r0,#0 must affect the very next fetch.
    for (offset, expected) in [(4, 2), (0, 3)] {
        let make = || {
            let mut s = dma_case(0x5020_0020, 0x2000_0000 + offset, 1, 1, 4);
            load(&[0x3401, 0x3501, 0x3601, 0xe7fb], 0x2000_0000, &mut s);
            arm_pio(&mut s.periph.pio0, &[0x8020], 9, 25, Tick(0));
            s
        };
        let mut s = checked_run(make, 32);
        assert_eq!(reg(&mut s, 0, if offset == 4 { 6 } else { 4 }), expected);
        assert_eq!(reg(&mut s, 0, 5), 8);
        // Align the rewritten loop head with a full PIO period.
        s.run_until(Tick(36));
        let before = s.block_ticks();
        // The probe countdown carried over from the short windows before tick 36
        // expires well before tick 160, so the rewritten loop runs as a block.
        s.run_until(Tick(160));
        let mut reference = make();
        for _ in 0..160 {
            reference.step_one();
        }
        assert_same(&reference, &s, "PIO-paced DMA rewrite");
        assert!(s.block_ticks() > before);
    }
}

#[test]
fn blocks_cpu_rewrites() {
    // STRH changes just the second half of MOV.W on reentry.
    let mut s = block_case(
        || {
            single(&[0x3401, 0xf04f, 0x0001, 0x800b, 0xe7fa], |s| {
                cpu(s, 0).r[1] = 0x2000_0004;
                cpu(s, 0).r[3] = 7;
            })
        },
        32,
    );
    assert_eq!(reg(&mut s, 0, 0), 7);
    // B to the next instruction keeps STR in the block. It replaces
    // both the ADD and the internal branch before the next lap.
    let mut s = block_case(
        || {
            single(&[0x3001, 0xe7ff, 0x600b, 0xe7fb], |s| {
                cpu(s, 0).r[1] = 0x2000_0000;
                cpu(s, 0).r[3] = 0xe7ff_3003;
            })
        },
        32,
    );
    assert_eq!(reg(&mut s, 0, 0), 22);
}

#[test]
fn blocks_dma_rewrite_mid_run() {
    for slot in [1, 4, 9, 13] {
        let make = || {
            let mut sys = dma_case(0x2000_0100, 0x2000_000c, slot, 1, 0x3f);
            load(&ALU_LOOP, 0x2000_0000, &mut sys);
            let mut source = vec![0x3401; slot as usize];
            source[slot as usize - 1] = 0x3409;
            load(&source, 0x2000_0100, &mut sys);
            sys.dma.write_reg(
                12,
                1 | (1 << 2) | (1 << 4) | (0x3f << 17),
                WriteKind::Normal,
            );
            sys
        };
        let mut s = checked_run(make, 39);
        assert_long_block_run(make, 1024);
        assert_eq!(reg(&mut s, 0, 4), if slot <= 6 { 60 } else { 52 });
    }
}

#[test]
fn blocks_window_edges_and_sp_limits() {
    for mpu in [true, false] {
        let mut s = checked_run(
            || {
                single(&[], |s| {
                    let pc = if mpu {
                        mpu_region(s, 0, 0x2000_0000, 0x2000_001f, 1, false);
                        mpu_region(s, 1, 0x2000_0020, 0x2000_003f, 1, false);
                        0x2000_0018
                    } else {
                        s.bus.sram().base() + s.bus.sram().size() as u32 - 26
                    };
                    load(&ALU_LOOP, pc, s);
                    cpu(s, 0).set_pc(pc);
                })
            },
            39,
        );
        assert_eq!(s.block_ticks(), 37);
        assert_eq!(reg(&mut s, 0, 4), 36);
    }
    for process in [false, true] {
        block_case(
            || {
                single(&ALU_LOOP, |s| {
                    let c = cpu(s, 0);
                    c.msplim = 0x2003_ff00;
                    c.psplim = 0x2002_ff00;
                    c.set_sp_process(0x2003_0000);
                    c.set_control(if process { 2 } else { 0 });
                })
            },
            32,
        );
    }
}

#[test]
fn blocks_divide_trap_and_resume() {
    for pos in [0, 1, 7, 13, 15, 16] {
        for trap in [false, true] {
            let mut code = vec![0x3401; pos];
            // ADDS clears Z so the back edge falls through after recovery.
            code.extend([0xfbb1, 0xf2f0, 0x3501, 0xd0fb - pos as u16, 0xe7fe]);
            let make = || {
                single(&code, |s| {
                    cpu(s, 0).r[1] = 7;
                    cpu(s, 0).r[2] = 99;
                    if trap {
                        s.scs0.write(0xd14, 1 << 4);
                    }
                    // Count in unstacked r6 and skip UDIV via stacked PC.
                    load(&[0x3601, 0x9806, 0x3004, 0x9006, 0x4770], 0x2000_0200, s);
                    vector(s, 3, 0x2000_0200);
                    vector(s, 6, 0x2000_0200);
                })
            };
            // A ten-tick run allows eight block instructions. Trap at the
            // first or last attempt. Only the early trap leaves room for
            // the four admitted instructions before the handler's BX.
            if trap && matches!(pos, 0 | 7) {
                let mut short = make();
                short.run_until(Tick(10));
                assert_eq!(short.block_ticks(), if pos == 0 { 4 } else { 7 });
                assert_eq!(reg(&mut short, 0, 2), 99);
            }
            let mut s = checked_run(make, 40);
            assert!(s.block_ticks() > 0);
            assert_eq!(reg(&mut s, 0, 4), pos as u32);
            assert_eq!(reg(&mut s, 0, 5), 1);
            assert_eq!(reg(&mut s, 0, 6), u32::from(trap));
            assert_eq!(reg(&mut s, 0, 2), if trap { 99 } else { 0 });
        }
    }
}

#[test]
fn blocks_sleep_and_events() {
    for hint in [0xbf30, 0xbf20, 0xbf40] {
        checked_run(|| single(&fused_prefix(vec![hint, 0xe7fe]), |_| {}), 32);
    }
}

#[test]
fn blocks_irq_deadlines_and_handler_bl() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for (systick, code) in [
        (true, &ALU_LOOP[..]),
        (false, &ALU_LOOP[..]),
        (false, &[0xe7fe][..]),
    ] {
        let mut s = block_case(
            || {
                single(code, |s| {
                    if systick {
                        s.scs0.systick_write(SYST_RVR, 31, 0);
                        s.scs0.systick_write(
                            SYST_CSR,
                            csr::ENABLE | csr::TICKINT | csr::CLKSOURCE,
                            0,
                        );
                        // Preserve EXC_RETURN in r6 across BL. The subroutine
                        // increments r7 and returns to BX r6.
                        load(
                            &[0x4676, 0x3501, 0xf000, 0xf801, 0x4730, 0x3701, 0x4770],
                            0x2000_0200,
                            s,
                        );
                        vector(s, 15, 0x2000_0200);
                    } else {
                        s.nvic0.write_reg(0x100, 1);
                        s.periph.timer0.write(Tick(0), 0x40, 1);
                        // The scheduler reserves the last microsecond for settling.
                        s.periph.timer0.write(Tick(0), 0x10, 2);
                        load(&TIMER_IRQ_HANDLER, 0x2000_0200, s);
                        vector(s, 16, 0x2000_0200);
                    }
                })
            },
            if systick { 180 } else { 340 },
        );
        if systick {
            assert!(reg(&mut s, 0, 7) > 0);
            assert_eq!(reg(&mut s, 0, 5), reg(&mut s, 0, 7));
        } else {
            assert_eq!(s.bus.sram().read32(0x2001_0000).unwrap(), 1);
        }
    }
}

fn pio_blink(s: &mut Rp2350System) {
    for pin in [7, 8] {
        enable_pad(&mut s.periph, pin);
    }
    route_pad(&mut s.periph, 25, 6);
    let pio = &mut s.periph.pio0;
    arm_pio(pio, &[0xe001, 0xe000], 1, 25, Tick(0));
    pio.write_reg(0xd8, 0xe081, WriteKind::Normal, Tick(0)); // SET PINDIRS, 1
}

#[test]
fn idle_spin_window_boundaries() {
    for code in [&[0xe7fe][..], &[0xf7ff, 0xbffe]] {
        for blink in [false, true] {
            let make = || {
                single(code, |s| {
                    if blink {
                        pio_blink(s);
                        s.set_external_gpio_input((1 << 25) | (1 << 7));
                        route_pad(&mut s.periph, 0, 5);
                        s.periph.sio.gpio.set_out(1);
                        s.periph.sio.gpio.set_oe(1);
                    }
                })
            };
            let s = block_case(make, 33);
            assert_eq!(s.block_ticks(), 31);
            if blink {
                assert_eq!(s.periph.pio0.last_gpio_in(), (1 << 7) | 1);
                compare_block_host_action(make, |s| s.set_external_gpio_input(1 << 8), true);
            }
        }
    }
}

#[test]
fn idle_spin_pio_feedback_after_set() {
    let make = || {
        single(&[0xe7fe], |s| {
            pio_blink(s);
            let pio = &mut s.periph.pio0;
            // JMP PIN skips SET X only if the preceding SET PINS has settled.
            pio.instr_mem[..4].copy_from_slice(&[0xe000, 0xe001, 0x00c0, 0xe021]);
            pio.sm_config[0].wrap_top = 3;
            pio.sm_config[0].jmp_pin = 25;
        })
    };
    for end in 12..=24 {
        let (mut reference, mut candidate) = (make(), make());
        for _ in 0..end {
            reference.step_one();
        }
        candidate.run_until(Tick(6));
        candidate.run_until(Tick(end));
        assert_same(&reference, &candidate, "JMP PIN");
        let (a, b) = (&reference.periph.pio0, &candidate.periph.pio0);
        assert_eq!(a.last_gpio_in(), b.last_gpio_in());
        assert_eq!(a.next_due(), b.next_due());
        assert_eq!(format!("{:?}", a.sm), format!("{:?}", b.sm));
        assert_eq!(b.sm[0].x, 0);
    }
}

#[test]
fn idle_spin_with_other_pad_sources() {
    block_case(|| single(&[0xe7fe], |s| pio_feedback(s, true)), 32);
    for routed in [false, true] {
        let make = || {
            single(&[0xe7fe], |s| {
                pio_blink(s);
                if routed {
                    route_pad(&mut s.periph, 0, 4);
                }
                let pwm = s.periph.pwm_mut();
                pwm.write(4, 2 << 4);
                pwm.write(0x0c, 8);
                pwm.write(0x10, 15);
                pwm.write(0, 1);
            })
        };
        compare_block_host_action(make, |s| s.set_external_gpio_input(1 << 8), true);
    }
}

#[test]
fn blocks_cross_pio_instructions() {
    for code in [&ALU_LOOP[..], &[0xe7fe]] {
        let s = block_case(|| single(code, pio_blink), 96);
        assert_eq!(s.block_ticks(), 94);
    }
}

fn pio_feedback(s: &mut Rp2350System, cross_block: bool) {
    pio_blink(s);
    let (pio, sm) = if cross_block {
        (&mut s.periph.pio1, 0)
    } else {
        (&mut s.periph.pio0, 1)
    };
    // §11.5.6.3. Feedback here must observe the immediately preceding SET.
    pio.input_sync_bypass = u32::MAX;
    // WAIT low, sample high then low, JMP PIN back over SET X, 1.
    pio.instr_mem[2..7].copy_from_slice(&[0x2020, 0x4001, 0x4001, 0x00c2, 0xe021]);
    pio.sm[sm].pc = 2;
    let cfg = &mut pio.sm_config[sm];
    cfg.wrap_bottom = 2;
    cfg.wrap_top = 6;
    cfg.in_base = 25;
    cfg.jmp_pin = 25;
    cfg.in_shift_right = false;
    cfg.autopush = true;
    cfg.push_threshold = 8;
    pio.clkdiv[sm].int = 1;
    pio.set_ctrl(1 | (1 << sm), Tick(0));
}

#[test]
fn blocks_cross_pio_feedback() {
    for cross_block in [false, true] {
        let s = block_case(|| single(&ALU_LOOP, |s| pio_feedback(s, cross_block)), 56);
        let reader = if cross_block {
            &s.periph.pio1.sm[0]
        } else {
            &s.periph.pio0.sm[1]
        };
        assert_eq!(reader.x, 0);
        assert_eq!(reader.isr, 0xa);
    }
}

#[test]
fn blocks_cross_pio_before_mmio() {
    for (address, value) in [
        (0x5020_0004, None),         // FSTAT
        (0x5020_000c, None),         // FLEVEL
        (0x5020_0024, None),         // RXF1
        (0xd000_0004, None),         // GPIO_IN
        (0x5020_00cc, Some(0)),      // EXECCTRL
        (0x5020_00d8, Some(0xe047)), // INSTR
        (0x5020_0000, Some(0x333)),  // CTRL, restart both SMs and dividers
    ] {
        let mut code = vec![0x3401; 41];
        code.extend([if value.is_some() { 0x6008 } else { 0x680d }, 0xe7fe]);
        let mut s = block_case(
            || {
                single(&code, |s| {
                    pio_feedback(s, false);
                    cpu(s, 0).r[..2].copy_from_slice(&[value.unwrap_or_default(), address]);
                })
            },
            48,
        );
        assert!(s.block_ticks() >= 41);
        if address == 0x5020_0024 {
            assert_eq!(reg(&mut s, 0, 5), 0xaa);
        }
    }
}

#[test]
fn blocks_cross_pio_before_fault_or_code_write() {
    for (op, address) in [(0xc960, 0x2001_0001), (0x8008, 0x2000_0030)] {
        let mut code = vec![0x3401; 32];
        code.extend([op, 0xe7fe]);
        let s = block_case(
            || {
                single(&code, |s| {
                    pio_blink(s);
                    cpu(s, 0).r[..2].copy_from_slice(&[0x3402, address]);
                    s.scs0.write(0xd24, 1 << 18);
                    load(&[0xe7fe], 0x2000_0200, s);
                    vector(s, 6, 0x2000_0200);
                })
            },
            48,
        );
        assert!(s.block_ticks() >= 32);
        assert_eq!(
            s.scs0.cfsr() & mimop_rp2350::scs::cfsr::UNALIGNED != 0,
            op == 0xc960
        );
    }
}

#[test]
fn blocks_cross_pio_fractional_autopull_and_stall() {
    let s = block_case(
        || {
            single(&ALU_LOOP, |s| {
                let pio = &mut s.periph.pio0;
                pio.clkdiv[0].frac = 128;
                arm_pio(pio, &[0x6020], 2, 25, Tick(0)); // OUT X, 32
                pio.sm_config[0].autopull = true;
                for word in [1, 2, 3, 4] {
                    pio.write_reg(0x10, word, WriteKind::Normal, Tick(0));
                }
            })
        },
        48,
    );
    assert_eq!(s.periph.pio0.sm[0].x, 4);
    assert!(s.periph.pio0.sm[0].stall.is_some());
}

fn delayed_pio(s: &mut Rp2350System) {
    let pio = &mut s.periph.pio0;
    pio.clkdiv[0].frac = 192;
    arm_pio(pio, &[0xff01, 0xff00], 3, 0, Tick(0));
}

#[test]
fn blocks_cross_pio_delays_with_lazy_pwm() {
    for frac in [192, 0, 85] {
        let s = block_case(
            || {
                single(&ALU_LOOP, |s| {
                    route_pad(&mut s.periph, 0, 4);
                    let pwm = s.periph.pwm_mut();
                    pwm.write(4, 2 << 4);
                    pwm.write(0x0c, 16);
                    pwm.write(0x10, 39);
                    pwm.write(0, 1);
                    let pio = &mut s.periph.pio0;
                    pio.clkdiv[0].frac = frac;
                    // Alternating WAIT polarities require both phases of GPIO0.
                    arm_pio(pio, &[0x2780, 0x2f00], 3, 0, Tick(0));
                })
            },
            192,
        );
        assert!(s.block_ticks() > 80, "frac {frac}: {}", s.block_ticks());
    }
}

#[test]
fn blocks_cross_interleaved_pio1_pio2_delays() {
    let s = block_case(
        || {
            single(&ALU_LOOP, |s| {
                s.periph.pio1.clkdiv[0].frac = 192;
                arm_pio(&mut s.periph.pio1, &[0xff01, 0xff00], 3, 1, Tick(0));
                s.periph.pio2.clkdiv[0].frac = 85;
                arm_pio(&mut s.periph.pio2, &[0xef01, 0xef00], 2, 2, Tick(0));
            })
        },
        192,
    );
    assert!(s.block_ticks() > 80, "{}", s.block_ticks());
}

#[test]
fn blocks_cross_fractional_pio_delays() {
    let make = || single(&ALU_LOOP, delayed_pio);
    let s = checked_run(make, 160);
    // Every individual divider period is too short for a chain.
    assert!(s.block_ticks() > 130, "{}", s.block_ticks());

    checked_run(
        || {
            let mut s = make();
            let pio = &mut s.periph.pio0;
            pio.clkdiv[1].int = 2;
            pio.clkdiv[1].frac = 85;
            pio.sm_config[1].wrap_top = 1;
            pio.set_ctrl(3, Tick(0));
            s
        },
        160,
    );
}

#[test]
fn blocks_pio_gpio_wait_after_delays() {
    let make = || {
        single(&ALU_LOOP, |s| {
            enable_pad(&mut s.periph, 3);
            let pio = &mut s.periph.pio0;
            pio.clkdiv[0].frac = 192;
            // WAIT GPIO3 follows the window boundary at tick 26, still in SET's delay.
            arm_pio(pio, &[0xe801, 0x2083, 0xc000], 3, 0, Tick(0));
        })
    };
    compare_block_host_action(make, |s| s.set_external_gpio_input(8), true);
    let mut s = make();
    s.run_until(Tick(26));
    s.set_external_gpio_input(8);
    s.run_until(Tick(52));
    assert_eq!(s.periph.pio0.irq_flags, 1);
}

#[test]
fn blocks_dma_ws2812_delays() {
    let make = || {
        let mut s = dma_case(0x2000_0100, 0x5020_0010, 80, 2, 0);
        load(&ALU_LOOP, 0x2000_0000, &mut s);
        route_pad(&mut s.periph, 16, 6);
        let pio = &mut s.periph.pio0;
        pio.clkdiv[0].frac = 192;
        pio.write_reg(
            0xd0,
            (1 << 17) | (24 << 25) | (1 << 30),
            WriteKind::Normal,
            Tick(0),
        );
        pio.write_reg(
            0xdc,
            (1 << 29) | (16 << 10) | (16 << 5) | (1 << 26),
            WriteKind::Normal,
            Tick(0),
        );
        pio.write_reg(0xd8, 0xe081, WriteKind::Normal, Tick(0));
        arm_pio(pio, &[0x6221, 0x1123, 0x1400, 0xa442], 18, 16, Tick(0));
        s
    };
    let s = checked_run(make, 400);
    assert!(s.block_ticks() > 340, "{}", s.block_ticks());
}

#[test]
fn blocks_stop_during_pio_delay() {
    // LDR r3, [r2] (SM_ADDR), STR r0, [r2, #4] (SM_INSTR), spin.
    let tail = [0x6813, 0x6050, 0xe7fe];
    for (op, address) in [
        (0x680d, 0x5020_000c),
        (0x8008, 0x2000_0030),
        (0xc960, 0x2001_0001),
    ] {
        let mut code = vec![0x3401; 32];
        code.push(op);
        code.extend(tail);
        let mut s = checked_run(
            || {
                single(&code, |s| {
                    delayed_pio(s);
                    cpu(s, 0).r[..3].copy_from_slice(&[0xe047, address, 0x5020_00d4]);
                    s.scs0.write(0xd24, 1 << 18);
                    load(&tail, 0x2000_0200, s);
                    vector(s, 6, 0x2000_0200);
                })
            },
            48,
        );
        assert!(s.block_ticks() >= 15);
        assert_eq!(
            s.scs0.cfsr() & mimop_rp2350::scs::cfsr::UNALIGNED != 0,
            op == 0xc960
        );
        assert_eq!(reg(&mut s, 0, 3), 1);
        assert_eq!(s.periph.pio0.sm[0].y, 7);
    }
}

#[test]
fn blocks_pio_and_host_input() {
    for divider in [4, 64] {
        let make = || {
            let mut s = pio_loop();
            enable_pad(&mut s.periph, 3);
            if divider == 64 {
                s.periph.pio0.set_ctrl(0, Tick(0));
            }
            load(&ALU_LOOP, 0x2000_0000, &mut s);
            arm_pio(
                &mut s.periph.pio0,
                &[0xe081, 0xe001, 0xe000],
                divider,
                25,
                Tick(0),
            );
            s
        };
        block_case(make, 48);
        compare_block_host_action(make, |s| s.set_external_gpio_input(8), true);
    }
}

fn compare_block_host_action(
    make: impl Fn() -> Rp2350System,
    action: impl Fn(&mut Rp2350System),
    expect_blocks: bool,
) {
    let mut reference = make();
    for _ in 0..26 {
        reference.step_one();
    }
    action(&mut reference);
    for tick in 27..=52 {
        reference.step_one();
        let mut candidate = make();
        candidate.run_until(Tick(26));
        action(&mut candidate);
        let before = candidate.block_ticks();
        candidate.run_until(Tick(tick));
        if tick == 52 {
            assert_eq!(candidate.block_ticks() > before, expect_blocks);
        }
        assert_same(&reference, &candidate, &format!("host action tick {tick}"));
        let (a, b) = (&reference.periph.pio0, &candidate.periph.pio0);
        assert_eq!(
            (a.next_due(), a.irq_flags, a.last_gpio_in()),
            (b.next_due(), b.irq_flags, b.last_gpio_in()),
            "host action tick {tick}"
        );
    }
}

#[test]
fn blocks_reload_and_restore() {
    for flash in [false, true] {
        let install = |s: &mut Rp2350System, add| {
            let mut code = ALU_LOOP;
            code[6] = add;
            if flash {
                let bytes: Vec<_> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
                s.load_flash_bytes(0x1000_0000, &bytes).unwrap();
                cpu(s, 0).set_pc(0x1000_0000);
            } else {
                load(&code, 0x2000_0000, s);
            }
        };
        let make = || single(&[], |s| install(s, 0x3401));
        block_case(make, 26);
        compare_block_host_action(make, |s| install(s, 0x3409), true);
    }
    let mut saved = single(&ALU_LOOP, |_| {});
    for _ in 0..26 {
        saved.step_one();
    }
    let bytes = saved.save_state().unwrap();
    compare_block_host_action(
        || single(&[0x6808, 0xe7fd], |s| cpu(s, 0).r[1] = 0x2000_0100),
        |s| s.restore_state(&bytes).unwrap(),
        true,
    );
}

fn assert_dma_window(reference: &Rp2350System, s: &Rp2350System, end: u64) {
    assert_same(reference, s, &format!("DMA window to {end}"));
    assert_eq!(reference.global_monitor, s.global_monitor);
    assert_eq!(reference.dma.settle_state(), s.dma.settle_state());
    assert_eq!(reference.dma.last_writer(), s.dma.last_writer());
    assert_eq!(format!("{:?}", reference.dma), format!("{:?}", s.dma));
    for (a, b) in [
        (&reference.periph.pio0, &s.periph.pio0),
        (&reference.periph.pio1, &s.periph.pio1),
        (&reference.periph.pio2, &s.periph.pio2),
    ] {
        assert_eq!(a.last_gpio_in(), b.last_gpio_in());
        assert_eq!(
            serde_json::to_vec(a).unwrap(),
            serde_json::to_vec(b).unwrap()
        );
    }
}

fn dma_windows(make: impl Fn() -> Rp2350System, ends: &[u64]) -> Rp2350System {
    let mut reference = make();
    let mut last = None;
    for &end in ends {
        while reference.current_tick().0 < end {
            reference.step_one();
        }
        let mut s = make();
        s.run_until(Tick(end));
        assert_dma_window(&reference, &s, end);
        last = Some(s);
    }
    last.unwrap()
}

const COPY_CTRL: u32 = 9 | (1 << 4) | (1 << 6) | (0x3f << 17);

#[test]
fn dma_lag_after_uart_destination_changes_to_sram() {
    let make = || {
        let mut s = dma_case(0x2000_0100, 0x4007_0000, 512, 0, 63);
        load(&ALU_LOOP, 0x2000_0000, &mut s);
        s
    };
    let mut reference = make();
    for _ in 0..40 {
        reference.step_one();
    }
    reference.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
    for end in 41..=104 {
        reference.step_one();
        let mut s = make();
        s.run_until(Tick(40));
        assert_eq!(s.block_ticks(), 0);
        s.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
        s.run_until(Tick(end));
        assert_dma_window(&reference, &s, end);
        if end == 104 {
            assert!(s.block_ticks() > 0);
        }
    }
}

#[test]
fn dma_lag_memcpy_and_ctrl_poll() {
    let make = || {
        let mut s = dma_case(0x2000_408c, 0x2000_008c, 4096, 2, 63);
        s.dma.write_reg(0x10, COPY_CTRL, WriteKind::Normal);
        let data: [u8; 16384] = std::array::from_fn(|i| i as u8);
        s.bus.sram_mut().load(0x2000_408c, &data);
        assert!(s.global_monitor.exclusive_read(0, 0x2000_088c, 4));
        assert!(s.global_monitor.exclusive_read(1, 0x2000_4090, 4));
        // MLA, SUBS, EOR.W with LSR #13, BNE, LDR CTRL, B .
        load(
            &[
                0xfb00, 0x2001, 0x3b01, 0xea80, 0x3050, 0xd1f9, 0x682c, 0xe7fe,
            ],
            0x2000_0000,
            &mut s,
        );
        cpu(&mut s, 0).r[..6].copy_from_slice(&[1, 1664525, 1013904223, 200, 0, 0x5000_000c]);
        s
    };
    let mut s = dma_windows(make, &[31, 799, 800, 801, 1024, 4095]);
    assert_ne!(reg(&mut s, 0, 4) & (1 << 26), 0);
    assert!(s.global_monitor.reservation(0).is_none());
    assert!(s.global_monitor.reservation(1).is_some());
    assert!(s.block_ticks() > 900);
}

fn lagging_copy(dst: u32) -> Rp2350System {
    let mut s = dma_case(0x2000_2000, dst, 220, 2, 63);
    s.dma.write_reg(0x10, COPY_CTRL, WriteKind::Normal);
    load(&[0x3002; 440], 0x2000_2000, &mut s);
    cpu(&mut s, 0).reg.set_sp_main(0x2004_0000);
    s.scs0.write(0xd08, 0x2000_1000);
    s
}

#[test]
fn dma_lag_exception_entry() {
    for (trap, number) in [(0xdf00, 11), (0xde00, 3)] {
        // The frame at SP-32 is reached on slot 60, 24 or 0.
        for dst in [0x2003_fef0, 0x2003_ff80, 0x2003_ffe0, 0x2000_0010] {
            let make = || {
                let mut s = lagging_copy(dst);
                load(&[0x3001; 60], 0x2000_0000, &mut s);
                load(&[trap], 0x2000_0078, &mut s);
                if dst == 0x2000_0010 {
                    // The replacement adds change r0 but preserve the exception boundary.
                    load(&[trap], 0x2000_2068, &mut s);
                }
                vector(&mut s, number, 0x2000_0400);
                load(&[0xe7fe], 0x2000_0400, &mut s);
                s
            };
            let mut s = dma_windows(make, &[40, 60, 61, 62, 63, 64, 70, 100, 230]);
            assert_eq!(u32::from(cpu(&mut s, 0).reg.exception_number), number);
            assert_eq!(reg(&mut s, 0, 0), if dst == 0x2000_0010 { 112 } else { 60 });
        }
    }
}

#[test]
fn dma_lag_systick() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let make = || {
        let mut s = lagging_copy(0x2000_3000);
        load(&COUNTER, 0x2000_0000, &mut s);
        load(&[0x3501, 0x4770], 0x2000_0200, &mut s);
        vector(&mut s, 15, 0x2000_0200);
        s.scs0.systick_write(SYST_RVR, 37, 0);
        s.scs0
            .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        s
    };
    let mut s = dma_windows(make, &[36, 37, 38, 39, 40, 75, 76, 77, 219, 220, 230]);
    assert!(reg(&mut s, 0, 5) >= 5);
}

#[test]
fn dma_lag_live_channel_registers() {
    for (offset, value) in [(8, 160), (0, 0x2000_20f0), (4, 0x2000_30f0)] {
        let make = || {
            let mut s = lagging_copy(0x2000_3000);
            // The LDR observes 60 completed slots, before its own tick's DMA write.
            load(&[0x3b01, 0xd1fd, 0x682c, 0xe7fe], 0x2000_0000, &mut s);
            cpu(&mut s, 0).r[3] = 30;
            cpu(&mut s, 0).r[5] = 0x5000_0000 + offset;
            s
        };
        let mut s = dma_windows(make, &[31, 59, 60, 61, 62, 100, 219, 230]);
        assert_eq!(reg(&mut s, 0, 4), value);
    }
}

#[test]
fn dma_lag_completion_boundaries() {
    for mode in 0..4 {
        let make = || {
            let mut s = dma_case(0x2000_0100, 0x2000_0200, 64, 2, 63);
            s.dma.write_reg(0x10, COPY_CTRL, WriteKind::Normal);
            if mode == 3 {
                for (addr, value) in [
                    (0x40, 0x2000_0200),
                    (0x44, 0x2000_0400),
                    (0x48, 64),
                    (0x4c, COPY_CTRL | (1 << 13)),
                ] {
                    s.dma.write_reg(addr, value, WriteKind::Normal);
                }
            }
            if mode == 1 {
                s.dma.write_reg(0x404, 1, WriteKind::Normal);
            } else if mode == 2 {
                for (addr, value) in [
                    (0x40, 0x2000_0200),
                    (0x44, 0x2000_0300),
                    (0x48, 8),
                    (0x50, COPY_CTRL | (1 << 13)),
                    (0x10, COPY_CTRL | (1 << 13)),
                ] {
                    s.dma.write_reg(addr, value, WriteKind::Normal);
                }
            }
            s
        };
        let s = dma_windows(make, &[31, 63, 64, 65, 66, 96]);
        assert!(s.block_ticks() >= 60);
        if mode == 0 {
            assert!(s.block_ticks() >= 94);
        }
        if mode >= 2 {
            assert_eq!(s.dma.last_writer(), Some(1));
        }
    }
}

#[test]
fn dma_lag_code_and_mixed_guards() {
    for offset in [0, 8, 16] {
        let make = || {
            let mut s = dma_case(0x2000_0100, 0x2000_0000 + offset, 128, 1, 63);
            // Three linked blocks, with back edges through already validated code.
            load(
                &[
                    0x3001, 0x3101, 0xe000, 0, 0x3201, 0x3301, 0xe000, 0, 0x3401, 0x3501, 0xe7f4,
                ],
                0x2000_0000,
                &mut s,
            );
            load(&[0x3601; 128], 0x2000_0100, &mut s);
            s
        };
        let mut s = dma_windows(make, &[8, 17, 64, 96]);
        assert!(reg(&mut s, 0, 6) > 0);
    }
    // A suffix can be safe on its own while its redirected head is not.
    let make = || {
        let mut s = dma_case(0x2000_0100, 0x2000_0000, 128, 1, 63);
        load(&[0x3001, 0x3101, 0x3201, 0xe7fb], 0x2000_0000, &mut s);
        load(&[0x3007], 0x2000_0100, &mut s);
        cpu(&mut s, 0).reg.set_pc(0x2000_0002);
        s
    };
    let mut s = dma_windows(make, &[9, 33, 96]);
    assert_eq!(reg(&mut s, 0, 0), 24 * 7);
    for address in [0x2000_0100, 0x2000_0200, 0x2000_0300] {
        let make = || {
            let mut s = dma_case(0x2000_0100, 0x2000_0200, 128, 2, 63);
            load(&[0x6808, 0x3001, 0x6008, 0xe7fb], 0x2000_0000, &mut s);
            cpu(&mut s, 0).r[1] = address;
            s
        };
        assert_eq!(dma_windows(make, &[9, 33, 96]).block_ticks(), 0);
        let with_prefix = || {
            let mut s = make();
            // The mixed successor must see the transfers during the prefix.
            load(&[0x3201, 0x3301, 0xe000], 0x2000_0000, &mut s);
            load(&[0x6808, 0x3001, 0x6008, 0xe7fb], 0x2000_0008, &mut s);
            s
        };
        assert_eq!(dma_windows(with_prefix, &[9, 33, 96]).block_ticks(), 3);
    }
}

#[test]
fn dma_lag_rechecks_cached_successor_for_incrementing_writes() {
    // A and B are stamped together before DMA starts. The fifth halfword
    // changes B after its first visit in the next window.
    let make = || {
        let mut s = parked_loop();
        load(&[0x3001, 0x3101, 0xe004], 0x2000_0000, &mut s);
        load(&[0x3201, 0x3301, 0xe7f4], 0x2000_0010, &mut s);
        load(&[0x3207], 0x2000_0100, &mut s);
        s
    };
    for end in [65, 66, 77, 120] {
        let mut reference = make();
        let mut s = make();
        for _ in 0..60 {
            reference.step_one();
        }
        s.run_until(Tick(60));
        assert!(s.block_ticks() > 50);
        for sys in [&mut reference, &mut s] {
            let ctrl = 5 | (1 << 6) | (63 << 17);
            for (addr, value) in [(0, 0x2000_0100), (4, 0x2000_0008), (8, 5), (12, ctrl)] {
                sys.dma.write_reg(addr, value, WriteKind::Normal);
            }
        }
        while reference.current_tick().0 < end {
            reference.step_one();
        }
        s.run_until(Tick(end));
        assert_dma_window(&reference, &s, end);
    }
}

#[test]
fn dma_lag_pio_wakes_and_arbitrates() {
    for (divider, second, remaining) in [(3, 0, 34), (3, 12, 34), (11, 128, 53)] {
        let make = || {
            let mut s = dma_case(0x2000_0100, PIO1_BASE + 0x18, 64, 2, 10);
            let pio = &mut s.periph.pio1;
            pio.instr_mem[0] = 0x80a0;
            pio.sm_config[2].wrap_top = 0;
            pio.clkdiv[2].int = divider;
            pio.set_ctrl(1 << 2, Tick(0));
            if second != 0 {
                for (addr, value) in [
                    (0x40, 0x2000_0100),
                    (0x44, 0x2000_0200),
                    (0x48, second),
                    (0x4c, COPY_CTRL | (1 << 13)),
                ] {
                    s.dma.write_reg(addr, value, WriteKind::Normal);
                }
            }
            s
        };
        let s = dma_windows(make, &[7, 19, 32, 80]);
        assert_eq!(s.dma.read_reg(8), remaining);
        assert!(s.block_ticks() > 70);
    }
}

#[test]
fn dma_lag_sram_end() {
    for read in [false, true] {
        let make = || {
            let edge = 0x2008_2000 - 32 * 4;
            let mut s = dma_case(
                if read { edge } else { 0x2000_0100 },
                if read { 0x2000_0200 } else { edge },
                64,
                2,
                63,
            );
            s.dma.write_reg(0x10, COPY_CTRL, WriteKind::Normal);
            s
        };
        let s = dma_windows(make, &[31, 32, 33, 34, 48]);
        // The first invalid beat halts the channel. CPU blocks may resume
        // immediately, with no out-of-range DMA access left to escape.
        assert!(s.block_ticks() >= 28);
        assert_eq!(s.dma.read_reg(8), 32);
        assert_ne!(s.dma.read_reg(12) & (1 << if read { 30 } else { 29 }), 0);
        assert!(!s.dma.has_active_channels());
    }
}

#[test]
fn dma_burst_overlap_and_fixed_endpoints() {
    for size in 0..=2 {
        for (src, dst, increments) in [
            (0x100, 0x104, 0x50),
            (0x104, 0x100, 0x50),
            (0x100, 0x104, 0x40),
            (0x104, 0x100, 0x10),
        ] {
            let make = || {
                let mut s = dma_case(0x2000_0000 + src, 0x2000_0000 + dst, 128, size, 63);
                let ctrl = 1 | (size << 2) | increments | (63 << 17);
                s.dma.write_reg(0x10, ctrl, WriteKind::Normal);
                let data: [u8; 528] = std::array::from_fn(|i| i as u8);
                s.bus.sram_mut().load(0x2000_0100, &data);
                assert!(s.global_monitor.exclusive_read(1, 0x2000_0120, 4));
                s
            };
            let s = dma_windows(make, &[73, 129]);
            assert!(s.block_ticks() > 0);
        }
    }
}

#[test]
fn dma_burst_resumes_after_reservation_loss_before_strex() {
    let make = || {
        let mut s = dma_case(0x2000_0100, 0x2000_0400, 128, 2, 63);
        s.dma.write_reg(0x10, COPY_CTRL, WriteKind::Normal);
        // LDREX r1,[r2] / SUBS r0,#1 / BNE / STREX r3,r1,[r2]
        load(
            &[0xe852, 0x1f00, 0x3801, 0xd1fd, 0xe842, 0x1300, 0xe7fe],
            0x2000_0000,
            &mut s,
        );
        cpu(&mut s, 0).r[..3].copy_from_slice(&[64, 0, 0x2000_0480]);
        s.step_one();
        assert!(s.global_monitor.reservation(0).is_some());
        s
    };
    // The first 33 slots cannot lag across the reservation loss.
    let mut s = dma_windows(make, &[32, 33, 72, 129, 130]);
    assert!(s.event_register(0));
    assert!(s.block_ticks() > 80);
    assert_eq!(reg(&mut s, 0, 3), 1);
}

fn dual_one_awake_copy(data: u32) -> Rp2350System {
    // The load between countdowns must see all earlier DMA slots, including
    // writes to its own data, but never the slot on the load's tick.
    dual(
        &[0xbf20, 0x3601, 0xe7fe],
        &[0x2310, 0x3b01, 0xd1fd, 0x6814, 0xe7fa],
        |s| {
            cpu(s, 1).reg.r[2] = data;
            load(&[0x1234; 128], 0x2000_2000, s);
            for (offset, value) in [(0, 0x2000_2000), (4, 0x2000_3000), (8, 64), (12, COPY_CTRL)] {
                s.dma.write_reg(offset, value, WriteKind::Normal);
            }
        },
    )
}

fn check_core1_dma_lag(make: impl Fn() -> Rp2350System) -> Rp2350System {
    let mut probe = make();
    probe.run_until(Tick(32));
    assert!(probe.is_wfe_sleeping(0));
    assert!(probe.dma.has_active_channels());
    // Unpaced DMA has no gap for a block unless the DMA slots can lag.
    assert!(probe.block_ticks() > 0);
    dma_windows(make, &(1..=80).collect::<Vec<_>>())
}

#[test]
fn dual_one_awake_dma_lag_data() {
    for (data, expected) in [(0x2000_3084, 0x1234_1234), (0x2000_4000, 0)] {
        let mut s = check_core1_dma_lag(|| dual_one_awake_copy(data));
        assert_eq!(reg(&mut s, 1, 4), expected);
        assert!(s.is_wfe_sleeping(0));
    }
}

#[test]
fn dual_one_awake_dma_lag_irq() {
    let mut s = check_core1_dma_lag(|| {
        let mut s = dual_one_awake_copy(0x2000_3000);
        s.dma.write_reg(0x404, 1, WriteKind::Normal);
        s.nvic0.write_reg(0x100, 1 << 10);
        load(&[0x3501, 0xe7fe], 0x2000_0200, &mut s);
        vector(&mut s, 26, 0x2000_0200);
        s
    });
    assert_eq!(reg(&mut s, 0, 5), 1);
    assert!(!s.is_wfe_sleeping(0));
}

#[test]
fn dual_one_awake_dma_lag_systick() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let mut s = check_core1_dma_lag(|| {
        let mut s = dual_one_awake_copy(0x2000_3000);
        load(&[0x3501, 0x4770], 0x2000_0200, &mut s);
        vector(&mut s, 15, 0x2000_0200);
        s.scs1.systick_write(SYST_RVR, 37, 0);
        s.scs1
            .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        s
    });
    assert_eq!(reg(&mut s, 1, 5), 2);
    assert!(s.is_wfe_sleeping(0));
}

#[test]
fn dual_and_single_branch_to_self() {
    let parked = || dual(&[0xe7fe], &[0xe7fe], |_| {});
    check(parked, 160);
    check(|| single(&[0xe7fe], |_| {}), 160);
    let mut sys = parked();
    sys.run_until(Tick(1_000_000));
    assert!(sys.dual_quantum_ticks() > 990_000);
    assert!(sys.dual_quantum_commits() < 64);
}

#[test]
fn dual_quantum_compute_and_delayed_pio() {
    for pio in [false, true] {
        let s = checked_run(
            || {
                dual(&COUNTER, &COUNTER, |s| {
                    if pio {
                        delayed_pio(s)
                    }
                })
            },
            128,
        );
        assert!(s.dual_quantum_ticks() > 80);
    }
}

fn checked_dual_pio(setup: impl Fn(&mut Rp2350System)) -> Rp2350System {
    let s = checked_run(|| dual(&COUNTER, &COUNTER, &setup), 96);
    assert!(s.dual_quantum_commits() > 0 && s.dual_quantum_ticks() > 80);
    s
}

#[test]
fn dual_quantum_pio_set() {
    checked_dual_pio(pio_blink);
}

#[test]
fn dual_quantum_pio_sideset_and_delays() {
    checked_dual_pio(|s| {
        pio_blink(s);
        let pio = &mut s.periph.pio0;
        pio.instr_mem[..2].copy_from_slice(&[0xf221, 0xe220]);
        pio.sm_config[0].sideset_base = 25;
        pio.sm_config[0].side_set.count = 1;
        pio.sideset_count_hw[0] = 1;
    });
}

#[test]
fn dual_quantum_pio_empty_pull() {
    let s = checked_dual_pio(|s| {
        arm_pio(&mut s.periph.pio0, &[0x80a0, 0xe021], 1, 25, Tick(0));
    });
    assert_eq!(s.periph.pio0.sm[0].pc, 0);
    assert_ne!(s.periph.pio0.fdebug & (1 << 24), 0);
}

#[test]
fn dual_quantum_pio_cross_block() {
    checked_dual_pio(|s| pio_feedback(s, true));
}

#[test]
fn dual_quantum_pio_pwm() {
    checked_dual_pio(|s| {
        pio_blink(s);
        route_pad(&mut s.periph, 0, 4);
        let pwm = s.periph.pwm_mut();
        pwm.write(4, 2 << 4);
        pwm.write(0x0c, 32);
        pwm.write(0x10, 63);
        pwm.write(0, 1);
    });
}

#[test]
fn dual_quantum_pio_leader_exit() {
    // MMIO declines before its effect. SVC takes the committed exit tail.
    for op in [0x680d, 0xdf00] {
        let mut code = vec![0x3401; 41];
        code.extend([op, 0xe7fe]);
        let mut s = checked_run(
            || {
                dual(&code, &COUNTER, |s| {
                    pio_feedback(s, false);
                    cpu(s, 0).r[1] = 0x5020_0024;
                    load(&[0xe7fe], 0x2000_0300, s);
                    vector(s, 11, 0x2000_0300);
                })
            },
            48,
        );
        assert!(s.dual_quantum_commits() > 0 && s.dual_quantum_ticks() >= 40);
        if op == 0x680d {
            assert_eq!(reg(&mut s, 0, 5), 0xaa);
        }
    }
}

#[test]
fn dual_quantum_pio_rollback() {
    // The conflicting read shortens the retry. PIO must see only the committed prefix.
    let mut trailer = vec![0x3401; 25];
    trailer.extend([0x680a, 0xe7fe]);
    let s = checked_run(
        || {
            dual(&[0x3401, 0x600c, 0xe7fc], &trailer, |s| {
                cpu(s, 0).r[1] = 0x2001_0000;
                cpu(s, 1).r[1] = 0x2001_0000;
                pio_feedback(s, true);
            })
        },
        48,
    );
    assert!(s.dual_quantum_rollbacks() > 0);
    assert!(s.dual_quantum_commits() > 0 && s.dual_quantum_ticks() >= 24);
}

#[test]
fn dual_quantum_conflicts() {
    // r2 points at the last word of r0's three-word range and PUSH's frame.
    for (a, b, offset) in [
        (0x6013, 0x6814, 0),
        (0x6814, 0x6013, 0),
        (0x6013, 0x6014, 0),
        (0x7013, 0x7054, 0),
        (0x6013, 0xc838, 0),
        (0x6813, 0xc038, 0),
        (0xc038, 0x6814, 0),
        (0xc838, 0x6014, 0),
        (0x6813, 0xb438, 0),
        (0x6013, 0x6814, -3),
        (0x8013, 0x7014, -1),
    ] {
        for early in [0, 1] {
            let mut code = [vec![0x3501; 32], vec![0x3601; 32]];
            code[0][12 + early * 8] = a;
            code[1][20 - early * 8] = b;
            let s = checked_run(
                || {
                    dual(&code[0], &code[1], |s| {
                        for i in 0..2 {
                            let c = cpu(s, i);
                            c.reg.set_sp_main(0x2001_000c);
                            c.r[0] = 0x2001_0000;
                            c.r[2] =
                                0x2001_0008u32.wrapping_add_signed(if i == 0 { offset } else { 0 });
                            c.r[3] = 0x1234 + i as u32;
                            c.r[4] = 0x55;
                        }
                    })
                },
                32,
            );
            assert!(s.dual_quantum_rollbacks() > 0, "{a:x} {b:x}");
        }
    }
}

// Enter at +12 so the branch back to the LDR puts the literal at +8
// inside the hull even on the first trip through the loop.
const LITERAL_LOOP: [u16; 8] = [0x4801, 0xe003, 0, 0, 0x1234, 0, 0x1824, 0xe7f7];

#[test]
fn dual_quantum_shared_literal() {
    let mut s = checked_run(
        || {
            dual(&[], &LITERAL_LOOP, |s| {
                // Only the leader runs the prefix. Its store starts exactly
                // at the exclusive end of the trailer's hull.
                let mut prefix = [0x3501; 16];
                prefix[10] = 0x6013;
                prefix[15] = 0xe005;
                load(&prefix, CORE1_CODE - 32, s);
                let c = cpu(s, 0);
                c.set_pc(CORE1_CODE - 32);
                c.r[2] = CORE1_CODE + 16;
                c.r[3] = 42;
                cpu(s, 1).set_pc(CORE1_CODE + 12);
            })
        },
        96,
    );
    assert!(s.dual_quantum_ticks() > 80);
    assert_eq!(s.dual_quantum_rollbacks(), 0);
    assert_eq!(s.bus.sram().read32(CORE1_CODE + 16), Some(42));
    for core in 0..2 {
        assert_eq!(reg(&mut s, core, 0), 0x1234);
    }
}

#[test]
fn dual_quantum_leader_overwrites_trailer_literal() {
    // Lockstep sees the original literal until tick 21. Speculation
    // exposes the new value immediately and must discard those loads.
    let mut leader = [0x3501; 32];
    leader[20] = 0x6013;
    let s = checked_run(
        || {
            dual(&leader, &LITERAL_LOOP, |s| {
                cpu(s, 0).r[2] = CORE1_CODE + 8;
                cpu(s, 0).r[3] = 0x5678;
                cpu(s, 1).set_pc(CORE1_CODE + 12);
            })
        },
        32,
    );
    assert!(s.dual_quantum_rollbacks() > 0);
}

#[test]
fn dual_quantum_full_trailer_hull_conflict_is_not_retried() {
    // The leader stops short of budget at WFE. Even a same-value store
    // conflicts with the trailer's fetch for the entire retired prefix.
    let mut leader = [0x3501; 13];
    leader[8] = 0x6013;
    leader[12] = 0xbf20;
    let s = checked_run(
        || {
            dual(&leader, &[0xe7fe], |s| {
                cpu(s, 0).r[2] = CORE1_CODE;
                cpu(s, 0).r[3] = 0xe7fe;
            })
        },
        32,
    );
    assert_eq!(s.dual_quantum_rollbacks(), 1);
}

#[test]
fn dual_quantum_code_retry() {
    for writer in 0..2 {
        let mut code = [vec![0x3401; 48], vec![0x3501; 48]];
        // A retry at the original PC must validate the restored second block.
        code[writer][30] = 0x6013;
        if writer == 0 {
            // Force a shorter retry after the trailer ran modified bytes.
            code[0][32] = 0x600b;
            code[1][26] = 0x680c;
        }
        let s = checked_run(
            || {
                dual(&code[0], &code[1], |s| {
                    cpu(s, 0).r[1] = 0x2001_0000;
                    cpu(s, 1).r[1] = 0x2001_0000;
                    let c = cpu(s, writer);
                    c.r[2] = if writer == 0 { CORE1_CODE } else { 0x2000_0000 } + 40;
                    c.r[3] = 0x3601_3601;
                })
            },
            48,
        );
        assert!(s.dual_quantum_rollbacks() > 0);
    }
}

#[test]
fn dual_quantum_exits() {
    for core in 0..2 {
        for trap in [false, true] {
            let mut code = vec![0x3401; 24];
            if trap {
                code.extend([0xfbb1, 0xf2f0]);
            } else {
                code.push(0xdf00);
            }
            code.push(0xe7fe);
            let s = checked_run(
                || {
                    let (a, b) = if core == 0 {
                        (&code[..], &COUNTER[..])
                    } else {
                        (&COUNTER[..], &code[..])
                    };
                    dual(a, b, |s| {
                        s.scs0.write(0xd14, 1 << 4);
                        s.scs1.write(0xd14, 1 << 4);
                        let mut handler = vec![0x3501; 16];
                        handler.push(if trap { 0xe7fe } else { 0x4770 });
                        load(&handler, 0x2000_0300, s);
                        vector(s, 11, 0x2000_0300);
                        vector(s, 3, 0x2000_0300);
                    })
                },
                56,
            );
            assert!(s.dual_quantum_ticks() > 10);
        }
    }
}

#[test]
fn dual_quantum_reservation() {
    for overlap in [false, true] {
        let mut a = vec![0x3401; 40];
        a[14] = 0x6013;
        let mut b = vec![0xe852, 0x1f00];
        b.extend([0x3101; 28]);
        b.extend([0xe842, 0x1300, 0xe7fe]);
        let mut s = checked_run(
            || {
                dual(&a, &b, |s| {
                    cpu(s, 0).r[2] = if overlap { 0x2001_0000 } else { 0x2001_0100 };
                    cpu(s, 1).r[2] = 0x2001_0000;
                })
            },
            40,
        );
        assert!(s.dual_quantum_ticks() > 12);
        assert_eq!(reg(&mut s, 1, 3), u32::from(overlap));
    }
}

#[test]
fn dual_quantum_random_shared_sram() {
    let mut seed = 123456789u32;
    for _ in 0..16 {
        let mut program = || {
            let mut code = vec![];
            for _ in 0..15 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let op = [
                    0x6000, 0x6800, 0x7000, 0x7800, 0x8000, 0x8800, 0x3401, 0x3503,
                ][(seed >> 29) as usize];
                code.push(if op < 0x6000 {
                    op
                } else {
                    op | ((seed >> 12) as u16 & 0x3c0) | 4 | ((seed >> 20) as u16 & 3)
                });
            }
            code.push(0xe7ef);
            code
        };
        let (a, b) = (program(), program());
        checked_run(
            || {
                dual(&a, &b, |s| {
                    for i in 0..2 {
                        cpu(s, i).r[0] = 0x2001_0000;
                        cpu(s, i).r[4..8].fill(seed + i as u32);
                    }
                })
            },
            40,
        );
    }
}

#[test]
fn dual_quantum_contention_backs_off() {
    let make = || {
        dual(&STORE_LOOP, &STORE_LOOP, |s| {
            for core in 0..2 {
                cpu(s, core).r[2] = 0x2001_0000;
            }
        })
    };
    let mut s = checked_run(make, 32);
    s.run_until(Tick(100_000));
    assert!((1..64).contains(&s.dual_quantum_rollbacks()));
}

#[test]
fn dual_quantum_undo_both_chains() {
    // Both cores overwrite their own word repeatedly before a late conflict.
    // The retry must read the original words and replay the increments once.
    let mut code = [
        [0x6813, 0x3301, 0x6013].repeat(10),
        [0x6813, 0x3301, 0x6013].repeat(10),
    ];
    code[0].extend([0x600b, 0xe7fe]);
    code[1].extend([0x680c, 0xe7fe]);
    let s = checked_run(
        || {
            dual(&code[0], &code[1], |s| {
                for core in 0..2 {
                    cpu(s, core).r[1] = 0x2001_0000;
                    cpu(s, core).r[2] = 0x2001_0010 + 4 * core as u32;
                }
            })
        },
        40,
    );
    assert!(s.dual_quantum_rollbacks() > 0 && s.dual_quantum_ticks() >= 24);
}

#[test]
fn dual_quantum_large_write_set() {
    // STMIA r0!, {r1-r7} across more words than the recorder can hold.
    let make = || {
        dual(&[0xc0fe, 0xe7fd], &COUNTER, |s| {
            cpu(s, 0).r[0] = 0x2001_0000;
            cpu(s, 0).r[1..8].fill(0x1234_5678);
        })
    };
    let mut reference = make();
    let mut candidate = make();
    for _ in 0..2400 {
        reference.step_one();
    }
    candidate.run_until(Tick(2400));
    assert_same(&reference, &candidate, "recorder overflow");
    assert!(candidate.dual_quantum_rollbacks() > 0);
}

fn quantum_random(seed: &mut u32) -> u32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    *seed
}

fn quantum_firmware(name: &str, horizon: u64) {
    use mimop_testkit::firmware::{build_m33_asm, build_m33_c};
    let dir = env!("CARGO_MANIFEST_DIR");
    let elf = if name == "dualcore_idle" {
        build_m33_asm(dir, name)
    } else {
        build_m33_c(dir, name)
    };
    let Some(elf) = elf else { return };
    let make = || {
        let mut s = Rp2350System::new();
        s.load_elf(&elf).unwrap();
        s
    };
    let (mut reference, mut candidate) = (make(), make());
    let mut seed = 0x5262_3500;
    while reference.current_tick().0 < horizon {
        let chunk = 1 + u64::from(quantum_random(&mut seed) % 200_000);
        let end = horizon.min(reference.current_tick().0 + chunk);
        while reference.current_tick().0 < end {
            reference.step_one();
            assert!(
                !reference.is_halted(),
                "{name} {:?}",
                reference.halt_reason()
            );
        }
        candidate.run_until(Tick(end));
        let context = format!("{name} at {end}");
        assert_same(&reference, &candidate, &context);
        for (a, b) in [
            (&reference.periph.pio0, &candidate.periph.pio0),
            (&reference.periph.pio1, &candidate.periph.pio1),
            (&reference.periph.pio2, &candidate.periph.pio2),
        ] {
            assert_eq!(
                postcard::to_allocvec(a).unwrap(),
                postcard::to_allocvec(b).unwrap(),
                "{context}"
            );
        }
    }
    assert!(candidate.core1_is_running());
    assert!(candidate.dual_quantum_commits() > 0);
    if name == "dualcore_idle" {
        // Random chunks cap each attempt below 2^20. An uninterrupted
        // candidate against the same reference also exercises the full cap.
        let mut uninterrupted = make();
        uninterrupted.run_until(Tick(horizon));
        assert_same(&reference, &uninterrupted, name);
        assert!(uninterrupted.dual_quantum_ticks() > horizon - 1000);
        assert!(uninterrupted.dual_quantum_commits() < 24);
    }
}

#[test]
fn dual_quantum_compute_boundaries() {
    quantum_firmware("dualcore_compute", 300_000);
}

#[test]
#[ignore = "multi-million tick step_one references for release builds"]
fn dual_quantum_long_firmware_boundaries() {
    for name in ["dualcore_compute", "dualcore_idle", "dualcore_pio"] {
        quantum_firmware(name, 4_000_000);
    }
}

#[test]
fn dual_quantum_random_programs() {
    let mut commits = 0;
    let mut rollbacks = 0;
    for case in 0..96u32 {
        let mut seed = case ^ 0x1f34_2289;
        let mut programs = [[0u16; 32]; 2];
        for (core, code) in programs.iter_mut().enumerate() {
            for op in &mut code[..31] {
                let bits = quantum_random(&mut seed);
                let base = [
                    0x6000, 0x6800, 0x7000, 0x7800, 0x8000, 0x8800, 0x3401, 0x3503,
                ][(bits >> 29) as usize];
                *op = if base < 0x6000 {
                    base
                } else {
                    base | ((bits >> 12) as u16 & 0x1c0) | 4 | ((bits >> 20) as u16 & 3)
                };
            }
            if case % 4 == 2 + core as u32 {
                code[10] = 0x6013;
            }
            code[31] = if case & 4 == 0 { 0xe7df } else { 0xe7fe };
        }
        let make = || {
            dual(&programs[0], &programs[1], |s| {
                for core in 0..2 {
                    let c = cpu(s, core);
                    c.r[0] = 0x2001_0000 + if case % 4 == 1 { 0 } else { core as u32 * 64 };
                    c.r[2] = if core == 0 { CORE1_CODE } else { 0x2000_0000 } + 4 * (seed % 15);
                    c.r[3] = 0x3601_3702;
                    c.r[4..8].fill(seed.wrapping_add(core as u32));
                }
            })
        };
        let (mut reference, mut candidate) = (make(), make());
        while reference.current_tick().0 < 512 {
            let end =
                512.min(reference.current_tick().0 + 1 + u64::from(quantum_random(&mut seed) % 97));
            // A pre-existing BusError halt-tick discrepancy for cross-core
            // code writes limits the comparison to pre-halt boundaries.
            while reference.current_tick().0 < end && !reference.is_halted() {
                reference.step_one();
            }
            if reference.is_halted() {
                break;
            }
            candidate.run_until(Tick(end));
            assert_same(&reference, &candidate, &format!("case {case} tick {end}"));
        }
        commits += candidate.dual_quantum_commits();
        rollbacks += candidate.dual_quantum_rollbacks();
    }
    assert!(commits > 0 && rollbacks > 0);
}

fn quantum_handshakes(fifo: bool) {
    let compute = [0x6813, 0x3301, 0x6013].repeat(16);
    // Same-tick FIFO delivery and lock arbitration depend on CPU0 going first.
    let exchange = if fifo {
        [[0x6543, 0x3501, 0x3501], [0x6d84, 0x3501, 0x3501]]
    } else {
        [[0x6801, 0x6001, 0x3501], [0x6801, 0x6804, 0x6004]]
    };
    let programs = exchange.map(|ops| {
        let mut code = vec![];
        for _ in 0..3 {
            code.extend_from_slice(&compute);
            code.extend(ops);
        }
        code.extend_from_slice(&compute);
        code.push(0xe7fe);
        code
    });
    let make = || {
        dual(&programs[0], &programs[1], |s| {
            for core in 0..2 {
                let c = cpu(s, core);
                c.r[0] = if fifo { 0xd000_0000 } else { 0xd000_0100 };
                c.r[2] = 0x2001_0000 + core as u32 * 4;
            }
        })
    };
    let (mut reference, mut candidate) = (make(), make());
    for round in 0..4 {
        let before = candidate.dual_quantum_commits();
        let start = round * 51;
        for offset in [12, 24, 36, 48, 49, 50, 51] {
            if round == 3 && offset > 48 {
                break;
            }
            let end = start + offset;
            while reference.current_tick().0 < end {
                reference.step_one();
            }
            candidate.run_until(Tick(end));
            assert_same(&reference, &candidate, &format!("fifo {fifo} tick {end}"));
            if offset == 48 {
                assert!(candidate.dual_quantum_commits() > before);
            }
            if offset == 51 {
                if fifo {
                    assert_eq!(reg(&mut candidate, 1, 4), 16 * (round as u32 + 1));
                } else {
                    assert_eq!(reg(&mut candidate, 0, 1), 1);
                    assert_eq!(reg(&mut candidate, 1, 1), 0);
                    assert_eq!(reg(&mut candidate, 1, 4), 1);
                }
            }
        }
    }
}

#[test]
fn dual_quantum_spinlock_handshake() {
    quantum_handshakes(false);
}

#[test]
fn dual_quantum_fifo_handshake() {
    quantum_handshakes(true);
}

#[test]
fn systick_wfe_loop_matches_step_one() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for mpu in [false, true] {
        for unprivileged in [false, true] {
            for dual_core in [false, true] {
                let make = || {
                    let thread = [0xbf20, 0x3401, 0xe7fc];
                    let setup = |s: &mut Rp2350System| {
                        if mpu {
                            mpu_region(s, 0, 0x2000_0000, 0x2003_ffff, 1, false);
                        }
                        cpu(s, 0).reg.set_control(u8::from(unprivileged));
                        s.scs0.systick_write(SYST_RVR, 37, 0);
                        s.scs0.systick_write(
                            SYST_CSR,
                            csr::ENABLE | csr::TICKINT | csr::CLKSOURCE,
                            0,
                        );
                    };
                    let mut sys = if dual_core {
                        dual(&thread, &[0x3501, 0xe7fd], setup)
                    } else {
                        single(&thread, setup)
                    };
                    load(&[0xbf20, 0x4770], 0x2000_0200, &mut sys);
                    vector(&mut sys, 15, 0x2000_0200);
                    sys
                };
                check(make, 300);
                let mut probe = make();
                let mut restores = 0;
                while probe.current_tick().0 < 300 && restores < 3 {
                    assert!(probe.step_one());
                    if probe.event_register(0) {
                        let mut restored = Rp2350System::new();
                        restored
                            .restore_state(&probe.save_state().unwrap())
                            .unwrap();
                        assert!(restored.event_register(0));
                        // Diagnostic counters are not part of a saved state.
                        restored.profile = probe.profile.clone();
                        let target = Tick(probe.current_tick().0 + 10);
                        probe.run_until(target);
                        restored.run_until(target);
                        assert_same(&probe, &restored, "SysTick WFE after restore");
                        restores += 1;
                    }
                }
                assert_eq!(restores, 3);
                probe.run_until(Tick(300));
                assert!(probe.batched_ticks() > 0);
                // Each SysTick wakes the loop once and its return lets the next WFE pass.
                assert_eq!(cpu(&mut probe, 0).reg.r[4], 2 * (300 / 38));
            }
        }
    }
}

#[test]
fn sev_allows_exactly_one_wfe_to_pass() {
    let mut sys = single(&[0xbf40, 0xbf20, 0xbf20], |_| {});
    sys.step_one();
    assert!(sys.event_register(0));
    sys.step_one();
    assert!(!sys.event_register(0));
    assert!(!sys.is_wfe_sleeping(0));
    sys.step_one();
    assert!(sys.is_wfe_sleeping(0));
}

fn sleep_probe(make: impl Fn() -> Rp2350System, target: u64) -> Rp2350System {
    let mut reference = make();
    while reference.current_tick().0 < target {
        assert!(reference.step_one());
    }
    let mut probe = make();
    probe.run_until(Tick(target));
    assert!(probe.batched_ticks() > 0);
    assert!(reference.save_state().unwrap() == probe.save_state().unwrap());
    probe
}

#[test]
fn sevonpend_shared_timer_alarm() {
    for asleep in [false, true] {
        let make = || {
            let other: &[u16] = if asleep { &[0xbf20, 0xe7fe] } else { &COUNTER };
            dual(&[0xbf20, 0x3501, 0xe7fe], other, |s| {
                s.scs0.write(0xd10, 1 << 4);
                s.scs1.write(0xd10, 1 << 4);
                s.periph.timer0.write(Tick(0), 0x40, 1);
                s.periph.timer0.write(Tick(0), 0x10, 2);
            })
        };
        let mut probe = sleep_probe(make, 512);
        assert!(probe.nvic0.is_pending(0) && probe.nvic1.is_pending(0));
        assert!(probe.event_register(0) && probe.event_register(1));
        assert_eq!(reg(&mut probe, 0, 5), 1);
        compare_far_targets(make, 300);
    }
}

#[test]
fn sevonpend_masked_systick() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    let make = || {
        dual(&COUNTER, &[0xbf20, 0xe7fe], |s| {
            cpu(s, 1).reg.primask = true;
            s.scs1.write(0xd10, 1 << 4);
            s.scs1.systick_write(SYST_RVR, 15, 0);
            s.scs1
                .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        })
    };
    let probe = sleep_probe(make, 32);
    assert!(probe.event_register(1));
    check(make, 18);
}

#[test]
fn sevonpend_host_edges_at_window_entry() {
    for core in 0..2 {
        for rom in [false, true] {
            for system in [false, true] {
                let make = || {
                    let mut s = if rom {
                        let mut s = Rp2350System::new();
                        s.set_boot_mode(BootMode::RomFlash(rom_flash_pwm_rom(false)))
                            .unwrap();
                        cpu(&mut s, 1 - core).reg.set_pc(0x180);
                        s
                    } else {
                        dual(&COUNTER, &COUNTER, |_| {})
                    };
                    load(&[0xbf20, 0x3501, 0xe7fe], CORE1_CODE + 0x100, &mut s);
                    cpu(&mut s, core).reg.set_pc(CORE1_CODE + 0x100);
                    scs(&mut s, core).write(0xd10, 1 << 4);
                    let mut s = settled(s);
                    assert!(s.is_wfe_sleeping(core));
                    if system {
                        let scs = scs(&mut s, core);
                        scs.set_pendst(true);
                        scs.set_pendst(false);
                    } else {
                        nvic(&mut s, core).set_pending(5);
                    }
                    s
                };
                let mut reference = make();
                let start = reference.current_tick().0;
                for delta in (1..=6).chain([32]) {
                    while reference.current_tick().0 < start + delta {
                        assert!(reference.step_one());
                    }
                    let mut probe = make();
                    probe.run_until(reference.current_tick());
                    assert!(
                        reference.save_state().unwrap() == probe.save_state().unwrap(),
                        "core={core} rom={rom} system={system} delta={delta}"
                    );
                }
                assert_eq!(reg(&mut reference, core, 5), 1);
            }
        }
    }
}

#[test]
fn primask_keeps_wfe_asleep_until_peer_sev() {
    for peer in [false, true] {
        let mut worker = vec![0x3301; 180];
        worker.extend([0xbf40, 0xe7fe]);
        let make = || {
            let sleeper = [0xbf20, 0x3501, 0xe7fe];
            let setup = |s: &mut Rp2350System| {
                cpu(s, 0).reg.primask = true;
                s.nvic0.write_reg(0x100, 1);
                s.periph.timer0.write(Tick(0), 0x40, 1);
                s.periph.timer0.write(Tick(0), 0x10, 1);
            };
            if peer {
                dual(&sleeper, &worker, setup)
            } else {
                single(&sleeper, setup)
            }
        };
        for target in (147..=154).chain(178..=188).chain([512]) {
            let mut reference = make();
            for _ in 0..target {
                assert!(reference.step_one());
            }
            let mut probe = make();
            probe.run_until(Tick(target));
            assert!(
                reference.save_state().unwrap() == probe.save_state().unwrap(),
                "peer={peer} tick={target}"
            );
            let awake = peer && target >= 181;
            assert_eq!(probe.is_wfe_sleeping(0), !awake);
            assert_eq!(probe.nvic0.is_pending(0), target >= 150);
            assert_eq!(reg(&mut probe, 0, 5), u32::from(peer && target > 186));
        }
    }
}

#[test]
fn sleeponexit_periodic_systick_matches_step_one() {
    use mimop_rp2350::systick::{SYST_CSR, SYST_RVR, csr};
    for peer in [false, true] {
        let make = || {
            let thread = [0x6001, 0x3501, 0xe7fd];
            let setup = |s: &mut Rp2350System| {
                cpu(s, 0).reg.r[0] = 0xe000_ed10;
                cpu(s, 0).reg.r[1] = mimop_rp2350::scs::scr::SLEEPONEXIT;
                s.scs0.systick_write(SYST_RVR, 31, 0);
                s.scs0
                    .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
                load(
                    &[0x3401, 0x2c03, 0xd101, 0x2100, 0x6001, 0x4770],
                    0x2000_0200,
                    s,
                );
                vector(s, 15, 0x2000_0200);
            };
            if peer {
                dual(&thread, &COUNTER, setup)
            } else {
                single(&thread, setup)
            }
        };
        check(make, 112);
        for target in [36, 64, 80, 112] {
            let probe = sleep_probe(make, target);
            if !peer && target == 80 {
                assert!(probe.asleep_skipped_ticks() > 0);
            }
        }
    }
}

const LOCK_WORD: u32 = 0x2002_0000;

fn assert_same_with_events(a: &Rp2350System, b: &Rp2350System) {
    assert_same(a, b, &format!("tick {}", a.current_tick().0));
    for core in 0..2 {
        assert_eq!(a.event_register(core), b.event_register(core));
    }
}

/// `run_until` with a split at every target and in one go. A split just
/// before the conflicting store can hide a chain that fails to decline it.
fn reservation_splits(
    make: impl Fn() -> Rp2350System,
    targets: impl IntoIterator<Item = u64>,
) -> Rp2350System {
    let mut reference = make();
    let mut split = make();
    let mut whole = make();
    for target in targets {
        while reference.current_tick().0 < target {
            assert!(reference.step_one());
        }
        split.run_until(Tick(target));
        whole = make();
        whole.run_until(Tick(target));
        assert_same_with_events(&reference, &split);
        assert_same_with_events(&reference, &whole);
    }
    assert!(reference.save_state().unwrap() == whole.save_state().unwrap());
    split
}

#[test]
fn own_strex_stays_in_window_until_wfe() {
    let code = fused_prefix(vec![0xe850, 0x1f00, 0xe840, 0x1200, 0xbf20, 0xbf20, 0xe7fe]);
    for (core, peer) in [(0, false), (0, true), (1, true)] {
        let make = || {
            let setup = |s: &mut Rp2350System| cpu(s, core).r[0] = LOCK_WORD;
            if !peer {
                single(&code, setup)
            } else if core == 0 {
                dual(&code, &COUNTER, setup)
            } else {
                dual(&COUNTER, &code, setup)
            }
        };
        let mut probe = make();
        probe.run_until(Tick(14));
        assert!(probe.batched_ticks() >= 13);
        assert_eq!(probe.batch_exits(), 0);
        assert!(probe.event_register(core));
        let s = reservation_splits(make, 12..=17);
        assert!(s.is_wfe_sleeping(core) && !s.event_register(core));
    }
}

#[test]
fn reservation_walking_stores() {
    let sleeper = [0xe852, 0x1f00, 0xbf20, 0x3501, 0xe7fe];
    for writer in 0..2 {
        for (worker, stride) in [
            (&[0x6013, 0x3204, 0xe7fc][..], 4),
            (&[0xc218, 0xe7fd][..], 8),
        ] {
            for (hit, pio) in [(true, false), (false, false), (true, true)] {
                let make = || {
                    let (a, b) = if writer == 0 {
                        (worker, &sleeper[..])
                    } else {
                        (&sleeper[..], worker)
                    };
                    dual(a, b, |s| {
                        cpu(s, writer).r[2] =
                            LOCK_WORD - 256 * stride - if stride == 8 { 4 } else { 0 };
                        cpu(s, 1 - writer).r[2] = LOCK_WORD + if hit { 0 } else { 4096 };
                        if pio {
                            pio_blink(s);
                        }
                    })
                };
                let t = 256 * worker.len() as u64 + 1;
                let mut s = reservation_splits(make, (t - 1..=t + 2).chain([t + 64]));
                assert_eq!(reg(&mut s, 1 - writer, 5), u32::from(hit));
                assert!(s.block_ticks() > 400, "{}", s.block_ticks());
            }
        }
    }
}

#[test]
fn reservation_dma_memcpy() {
    for asleep in [false, true] {
        let make = || {
            let wait = [0xe852, 0x1f00, 0xbf20, 0x3501, 0xe7fe];
            let busy = [0xe852, 0x1f00, 0x3401, 0xe7fd];
            dual(if asleep { &wait } else { &busy }, &wait, |s| {
                for i in 0..2 {
                    cpu(s, i).r[2] = LOCK_WORD;
                }
                for (addr, value) in [
                    (0, 0x2001_0000),
                    (4, LOCK_WORD - 1024),
                    (8, 512),
                    (12, COPY_CTRL),
                ] {
                    s.dma.write_reg(addr, value, WriteKind::Normal);
                }
            })
        };
        let mut s = reservation_splits(make, (255..=259).chain([320]));
        assert!(s.batched_ticks() > 200);
        for i in 0..2 {
            assert!(s.event_register(i));
            if asleep || i == 1 {
                assert_eq!(reg(&mut s, i, 5), 1);
            }
        }
        if !asleep {
            assert!(s.block_ticks() > 100, "{}", s.block_ticks());
        }
        let mut s = make();
        s.run_until(Tick(256));
        assert!(s.is_wfe_sleeping(1));
        s.run_until(Tick(257));
        assert!(!s.is_wfe_sleeping(1));
        assert_eq!(reg(&mut s, 1, 5), 0);
        s.run_until(Tick(263));
        assert_eq!(reg(&mut s, 1, 5), 1);
    }
}

#[test]
fn reservation_quantum_then_wfe() {
    let mut store = vec![0x3401; 128];
    store[80] = 0x6013;
    let mut reserve = vec![0xe852, 0x1f00];
    reserve.extend([0x3401; 90]);
    reserve.extend([0xbf20, 0x3501, 0xe7fe]);
    for (writer, first, second) in [(0, &store, &reserve), (1, &reserve, &store)] {
        let mut s = reservation_splits(
            || {
                dual(first, second, |s| {
                    for i in 0..2 {
                        cpu(s, i).r[2] = LOCK_WORD;
                    }
                })
            },
            (79..=83).chain(91..=94).chain([120]),
        );
        assert!(s.dual_quantum_ticks() > 32);
        assert_eq!(reg(&mut s, 1 - writer, 5), 1);
    }
}

fn reservation_program(ops: &[u16]) -> Vec<u16> {
    let mut code = Vec::new();
    for &op in ops {
        match op {
            0..=2 => code.extend([0xe850 + op, 0x3f00]),
            3..=5 => code.extend([0xe840 + op - 3, 0x3400]),
            6 => code.extend([0xf3bf, 0x8f2f]),
            7..=9 => code.push(0x6003 + 8 * (op - 7)),
            10 => code.push(0xbf20),
            11 => code.push(0xbf40),
            12 => code.push(0x3501),
            _ => code.push(0xbf00),
        }
    }
    code.push(0xe7fe - code.len() as u16);
    code
}

#[test]
fn rosc_dormant_replay_after_gpio() {
    let mut s = parked_loop();
    enable_pad(&mut s.periph, 2);
    s.set_gpio_drive(4, 0);
    s.periph.io_bank0.write(0x4002_82d8, 0x800);
    // Load the keyword and ROSC_DORMANT, then park after the write.
    let code = [
        0x4801u16, 0x4902, 0x6008, 0xe7fe, 0x6d61, 0x636f, 0x8010, 0x400e,
    ];
    let bytes: Vec<_> = code.into_iter().flat_map(u16::to_le_bytes).collect();
    s.bus.sram_mut().load(0x2000_0000, &bytes);
    s.run_until(Tick(100));
    assert!(s.is_dormant(), "{:?}", s.halt_reason());
    let mut slow = s.fork().unwrap();
    let mut fast = s.fork().unwrap();
    for t in [1000, 1013, 1014, 1015, 1100] {
        while slow.current_tick() < Tick(t) {
            assert!(slow.step_one());
        }
        fast.run_until(Tick(t));
        assert_same(&slow, &fast, "ROSC");
        // One cycle of 11 MHz.
        assert_eq!(fast.is_dormant(), t < 1014);
        if t == 1000 {
            slow.set_gpio_drive(4, 4);
            fast.set_gpio_drive(4, 4);
        }
    }
}

use mimop_testkit::hazard3 as hazard3_firmware;

#[test]
fn hazard3_windows_at_every_tick() {
    let Some(elf) = hazard3_firmware::assemble(
        0x10000000,
        "li t0,0xd0000000
li t1,3
sw t1,0x1a4(t0)
li t1,22
sw t1,0x1b8(t0)
sw zero,0x1bc(t0)
li t1,128
csrw mie,t1
li t1,1
sw t1,0x10(t0)
wfi
csrr a0,mip
li t1,-1
sw t1,0x1bc(t0)
sw t1,0x180(t0)
addi a1,a1,1
j .
.org 256
li t0,0xd0000000
li t1,0x4000001
csrw 0xbe0,t1
li t1,2048
csrw mie,t1
wfi
csrr a0,mip
li t1,255
sw t1,0x18c(t0)
li t1,42
sw t1,0x54(t0)",
    ) else {
        return;
    };
    for dual in [false, true] {
        let make = || {
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            if dual {
                sys.launch_core1(0x10000100, 0x20008000, 0x10000200);
            }
            sys
        };
        let s = checked_run(make, 48);
        assert!(s.batched_ticks() > 0);
        let CpuCore::RiscV(h) = &s.core0 else {
            panic!()
        };
        assert_eq!(h.reg(10), 128);
        if dual {
            assert_eq!(s.periph.sio_debug_read(0, 0x58), 42);
        }
        let mut mid = make();
        mid.run_until(Tick(18));
        let mut restored = Rp2350System::new();
        restored.restore_state(&mid.save_state().unwrap()).unwrap();
        restored.run_until(Tick(48));
        assert!(restored.save_state().unwrap() == s.save_state().unwrap());
    }
}

#[test]
fn hazard3_xosc_poll_boundaries() {
    let Some(elf) = hazard3_firmware::assemble(
        0x10000000,
        "li a0,0x40048000
li a1,1
sw a1,12(a0)
li a1,0xfabaa0
sw a1,0(a0)
poll: lw a2,4(a0)
bgez a2,poll
li a3,42",
    ) else {
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys
    };
    checked_run(make, 40);
    let mut reference = make();
    for tick in 3198..3220 {
        while reference.current_tick().0 < tick {
            assert!(reference.step_one());
        }
        let mut fast = make();
        fast.run_until(Tick(tick));
        assert_same(&reference, &fast, "XOSC startup");
        assert!(fast.batched_ticks() > 3100);
    }
}

#[test]
fn hazard3_gpio_in_poll() {
    let Some(elf) = hazard3_firmware::assemble(
        0x10000000,
        "li a0,0xd0000000
poll: lw a2,4(a0)
andi a2,a2,4
beqz a2,poll
addi a3,a3,1
j poll",
    ) else {
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        enable_pad(&mut sys.periph, 2);
        sys
    };
    let (mut reference, mut fast) = (make(), make());
    for i in 0..40 {
        for sys in [&mut reference, &mut fast] {
            sys.set_gpio_drive(4, if i % 3 == 1 { 4 } else { 0 });
        }
        let until = fast.current_tick().0 + 1 + (i * 7) % 23 + if i % 5 == 0 { 2000 } else { 0 };
        while reference.current_tick().0 < until {
            assert!(reference.step_one());
        }
        fast.run_until(Tick(until));
        assert_same(&reference, &fast, &format!("change {i}"));
    }
    assert!(fast.batched_ticks() > 10_000);
}

#[test]
fn hazard3_unblock_and_doorbell_handler() {
    let Some(elf) = hazard3_firmware::assemble(
        0x10000000,
        "la t0,handler
csrw mtvec,t0
li t0,0x4000001
csrw 0xbe0,t0
li t0,2048
csrw mie,t0
csrsi mstatus,8
.word 0x2033
li a0,42
j .
.balign 4
handler:
csrr a1,0xbe4
li t0,0xd0000000
li t1,1
sw t1,0x18c(t0)
mret
.org 256
.rept 14
nop
.endr
.word 0x102033
li t0,0xd0000000
li t1,1
sw t1,0x180(t0)
j .",
    ) else {
        return;
    };
    let make = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys.launch_core1(0x10000100, 0x20008000, 0x10000200);
        sys
    };
    let s = checked_run(make, 36);
    let CpuCore::RiscV(h) = &s.core0 else {
        panic!()
    };
    assert_eq!((h.reg(10), h.reg(11)), (42, 26 * 4));
    assert_eq!(h.irq_levels(), 0);
    let mut mid = make();
    mid.run_until(Tick(16));
    let CpuCore::RiscV(h) = &mid.core0 else {
        panic!()
    };
    assert_eq!(h.reg(10), 42);
    mid.run_until(Tick(21));
    let CpuCore::RiscV(h) = &mid.core0 else {
        panic!()
    };
    assert_eq!(h.irq_levels(), 1 << 26);
    let mut restored = Rp2350System::new();
    restored.restore_state(&mid.save_state().unwrap()).unwrap();
    restored.run_until(Tick(36));
    assert!(restored.save_state().unwrap() == s.save_state().unwrap());
}

#[test]
fn hazard3_rewritten_sram_and_mixed_cores() {
    let Some(elf) = hazard3_firmware::assemble(
        0x20000000,
        "
.option norvc
la t0,patch
li t1,0x00250513
li t2,8
patch: addi a0,a0,1
bltu a0,t2,patch
sw t1,0(t0)
j patch
.org 256
.short 0x3101,0xe7fd",
    ) else {
        return;
    };
    for mixed in [false, true] {
        let s = checked_run(
            || {
                let mut s = Rp2350System::new();
                s.load_elf(&elf).unwrap();
                if mixed {
                    s.core1 = Rp2350System::new().core1;
                    s.launch_core1(0x20000101, 0x20008000, 0x20000200);
                }
                s
            },
            48,
        );
        let CpuCore::RiscV(h) = &s.core0 else {
            panic!()
        };
        assert!(h.reg(10) > 8 && h.reg(10).is_multiple_of(2));
    }
}

#[test]
fn hazard3_sleep_deadlines() {
    for wait in ["wfi", ".word 0x2033"] {
        let Some(elf) = hazard3_firmware::assemble(
            0x10000000,
            &format!(
                "
li t0,0xd0000000
li t1,3
sw t1,0x1a4(t0)
li t1,42
sw t1,0x1b8(t0)
sw zero,0x1bc(t0)
li t1,128
csrw mie,t1
{wait}
csrr a0,mip"
            ),
        ) else {
            return;
        };
        let s = checked_run(
            || {
                let mut s = Rp2350System::new();
                s.load_elf(&elf).unwrap();
                s
            },
            60,
        );
        assert!(s.asleep_skipped_ticks() > 20);
        let CpuCore::RiscV(h) = &s.core0 else {
            panic!()
        };
        assert_eq!(h.reg(10), 128);
    }
}

#[test]
fn hazard3_interrupt_during_poll() {
    for read in [
        "lw a0,40(a3)",
        "lw a0,0x1b0(t0)",
        "csrr a0,mcycle",
        "lw a0,0x50(t0)",
    ] {
        let Some(elf) = hazard3_firmware::assemble(
            0x10000000,
            &format!(
                "
csrw mcountinhibit,zero
la t2,handler
csrw mtvec,t2
li t0,0xd0000000
li t1,3
sw t1,0x1a4(t0)
li t1,58
sw t1,0x1b8(t0)
sw zero,0x1bc(t0)
li t1,128
csrw mie,t1
csrsi mstatus,8
li a3,0x400b0000
li a1,96
poll: {read}
bltu a0,a1,poll
j .
.balign 64
handler: csrr a2,mcause
j ."
            ),
        ) else {
            return;
        };
        let s = checked_run(
            || {
                let mut s = Rp2350System::new();
                s.load_elf(&elf).unwrap();
                s
            },
            72,
        );
        let CpuCore::RiscV(h) = &s.core0 else {
            panic!()
        };
        assert_eq!(h.reg(12), 0x80000007);
        assert!(s.poll_ff_ticks() > 10, "{read}");
    }
}

#[test]
fn hazard3_counter_boundaries() {
    for code in [
        "li a0,0xd0000000
li a1,1
poll: lw a2,0x1b0(a0)
bltu a2,a1,poll",
        "li a0,0x400b0000
lw a3,40(a0)
li a4,1
poll: lw a5,40(a0)
mv a6,a4
sub a7,a5,a3
sub a4,a4,a7
mv a3,a5
bltu a7,a6,poll",
        "li a0,-20
csrw mcycle,a0
csrw mcountinhibit,zero
rdcycle a1
li a2,39
poll: rdcycle a3
sub a3,a3,a1
bltu a3,a2,poll",
    ] {
        let Some(elf) = hazard3_firmware::assemble(0x10000000, &format!("{code}\nli s0,42")) else {
            return;
        };
        let s = checked_run(
            || {
                let mut s = Rp2350System::new();
                s.load_elf(&elf).unwrap();
                s
            },
            167,
        );
        let CpuCore::RiscV(h) = &s.core0 else {
            panic!()
        };
        assert_eq!(h.reg(8), 42);
        assert!(s.poll_ff_ticks() > 20);
    }
}

// RP2350 §§6.5.1–2, 8.1.3.5. Only WAKE_EN can pause TIMER1 while awake.
fn check_awake_clock_windows(mut s: Rp2350System) {
    s.periph.timer1.write(Tick(0), 0x10, 4);
    for _ in 0..20 {
        assert!(s.step_one());
    }
    assert_eq!(s.periph.sysctrl.clocks.read(0xc0, 20) & (1 << 20), 0);
    let mut fast = s.fork().unwrap();
    let mut seed = 37u32;
    for _ in 0..20 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let t = Tick(s.current_tick().0 + 1 + u64::from(seed % 151));
        while s.current_tick() < t {
            assert!(s.step_one());
        }
        fast.run_until(t);
        assert!(
            s.save_state().unwrap() == fast.save_state().unwrap(),
            "{t:?}"
        );
    }
    assert!(fast.batched_ticks() * 10 > (fast.current_tick().0 - 20) * 9);
}

#[test]
fn awake_clock_windows_arm() {
    let mut s = parked_loop();
    s.periph
        .sysctrl
        .clocks
        .write(0xb8, 1 << 20, WriteKind::Clr, 0);
    s.run_until(Tick(1000));
    assert!(s.batched_ticks() > 900);
    let mut s = parked_loop();
    let code = [0x6008u16, 0x6088, 0x2240, 0x3a01, 0xd1fd, 0xe7f9];
    s.bus.sram_mut().load(
        0x20000000,
        &code
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    );
    let CpuCore::Arm(cpu) = &mut s.core0 else {
        unreachable!()
    };
    cpu.reg.r[0] = 1 << 20;
    cpu.reg.r[1] = 0x400110b0;
    check_awake_clock_windows(s);
}

#[test]
fn awake_clock_windows_hazard3() {
    let Some(elf) = hazard3_firmware::assemble(
        0x10000000,
        "
li t0,0x400110b0
li t1,0x100000
2: sw t1,0(t0)
sw t1,8(t0)
li t2,64
3: addi t2,t2,-1
bnez t2,3b
j 2b",
    ) else {
        return;
    };
    let mut s = Rp2350System::new();
    s.load_elf(&elf).unwrap();
    check_awake_clock_windows(s);
}

// RP2350 §§6.5.1–2, 8.1.3.5. The last WFI switches the PWM clock.
#[test]
fn pwm_sleep_window_boundary() {
    for stop in [true, false] {
        let mut s = parked_loop();
        s.periph.pwm_mut().write(0, 1);
        s.periph.sysctrl.clocks.write(
            0xb4,
            if stop { 1 << 25 } else { 1 << 18 },
            WriteKind::Clr,
            0,
        );
        let code = [0x2040u16, 0x3801, 0xd1fd, 0xbf30, 0xe7fe];
        s.bus.sram_mut().load(
            0x20000000,
            &code
                .into_iter()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>(),
        );
        // The host's PWM write reaches the pads in the first full tick.
        assert!(s.step_one());
        let mut fast = s.fork().unwrap();
        let mut s = s.fork().unwrap(); // A fork starts new profile counters.
        for _ in 1..1000 {
            assert!(s.step_one());
        }
        fast.run_until(Tick(1000));
        assert_same(&s, &fast, "PWM across WFI");
        assert!(fast.asleep_skipped_ticks() > 800);
    }
}

// As `ws2812_strip_pio` of the RP2040, with the LED of the XIAO RP2350.
#[test]
fn ws2812_board_pixel() {
    use mimop::components::ws2812::{Order, PixelConfig, Strip};
    let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "board_pixel")
    else {
        return;
    };
    let start = || {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        let led = PixelConfig {
            data: 22,
            power: Some(23),
            width: 1,
            height: 1,
            order: Order::Grb,
        };
        sys.periph.strips.set_board(Some(led), 150_000_000);
        let strip = Strip::new(8, 1, Order::Grb, 150_000_000).unwrap();
        sys.periph.strips.attach(22, strip).unwrap();
        sys
    };
    let (mut slow, mut fast) = (start(), start());
    let mut seed = 0x912417u32;
    while slow.current_tick().0 < 60_000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(slow.current_tick().0 + 1 + u64::from(seed % 1301));
        while slow.current_tick() < end {
            slow.step_one();
        }
        fast.run_until(end);
        assert_eq!(
            format!("{:?}", slow.periph.strips),
            format!("{:?}", fast.periph.strips)
        );
    }
    let strips = &fast.periph.strips;
    assert_eq!(strips.board_frame(60_000).unwrap().rgb888, [0, 0, 255]);
    assert_eq!(
        strips.frame(60_000).unwrap().rgb888,
        (0..8u8)
            .map(|i| i * 36)
            .flat_map(|x| [x, x.wrapping_mul(3), 255 - x])
            .collect::<Vec<_>>()
    );
}
