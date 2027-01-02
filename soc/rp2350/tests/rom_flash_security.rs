use mimop::bus::MockBus;

use mimop_rp2350::bootrom::{BootMode, BootRom};
use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::cpu::ExecMode;
use mimop_rp2350::cpu::execute::{CpuError, execute_one};

#[test]
fn secure_cpu_banks_ns_sysm_and_handles_bxns() {
    let base = 0x2000_0000;
    let mut bus = MockBus::new(base, 0x100);
    for (offset, hw) in [(0, 0xf380u16), (2, 0x8888), (4, 0xf3ef), (6, 0x8188)] {
        bus.load(base + offset, &hw.to_le_bytes());
    }
    let mut state = CpuState::default();
    state.coproc.enable_security();
    state.reg.set_pc(base);
    state.reg.set_sp_main(base + 0x80);
    state.reg.r[0] = 0x2000_0120;
    execute_one(&mut state, &mut bus, &()).unwrap();
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.r[1], 0x2000_0120);
    assert_eq!(state.reg.sp_main(), base + 0x80);

    bus.load(base + 8, &0x470cu16.to_le_bytes());
    state.reg.set_pc(base + 8);
    state.reg.r[1] = base + 0x41;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.pc(), base + 0x40);
    state.reg.set_pc(base + 8);
    state.reg.r[1] = base + 0x40;
    assert!(matches!(
        execute_one(&mut state, &mut bus, &()),
        Err(CpuError::NonSecureExecution { target }) if target == base + 0x40
    ));

    bus.load(base + 10, &0x478cu16.to_le_bytes());
    state.reg.set_pc(base + 10);
    state.reg.r[1] = base + 0x41;
    execute_one(&mut state, &mut bus, &()).unwrap();
    assert_eq!(state.reg.pc(), base + 0x40);
    assert_eq!(state.reg.lr(), base + 13);
    state.reg.set_pc(base + 10);
    state.reg.r[1] = base + 0x40;
    assert!(matches!(
        execute_one(&mut state, &mut bus, &()),
        Err(CpuError::NonSecureExecution { target }) if target == base + 0x40
    ));
}
use mimop_rp2350::errata::ErrataConfig;
use mimop_rp2350::system::{CpuCore, Rp2350System};

#[test]
fn non_secure_exc_return_and_fnc_return_halt_explicitly() {
    for (target, handler) in [
        (0xFFFF_FFB9, true),
        (0xFFFF_FFA9, true),
        (0xFEFF_FFFE, false),
        (0xFEFF_FFFF, false),
    ] {
        let mut sys = Rp2350System::new();
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x4700u16.to_le_bytes());
        let CpuCore::Arm(state) = &mut sys.core0 else {
            unreachable!()
        };
        state.coproc.enable_security();
        state.reg.set_pc(0x2000_0100);
        state.reg.set_sp_main(0x2008_0000);
        state.reg.r[0] = target;
        if handler {
            state.reg.set_mode(ExecMode::Handler);
        }
        assert!(!sys.step_one(), "target {target:#x}");
        assert!(
            sys.halt_reason().unwrap().contains("Non-secure execution"),
            "target {target:#x}: {:?}",
            sys.halt_reason()
        );
    }
}

fn pc(core: &CpuCore) -> u32 {
    match core {
        CpuCore::Arm(state) => state.reg.pc(),
        CpuCore::RiscV(_) => panic!("expected Arm"),
    }
}

fn system_with_rom(rom: BootRom) -> Rp2350System {
    let stepping = match rom.version() {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => panic!("unsupported ROM version"),
    };
    let variant = mimop_rp2350::errata::REGISTRY
        .variant(stepping, "QFN60")
        .unwrap();
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys
}

fn run(version: u8, path: std::path::PathBuf, target: u32, wait: std::ops::RangeInclusive<u32>) {
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    assert_eq!(rom.version(), version);
    let stepping = match version {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => unreachable!(),
    };
    let variant = mimop_rp2350::errata::REGISTRY
        .variant(stepping, "QFN60")
        .unwrap();
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    let mut core0_at_prolog = false;
    let mut core1_waiting = false;
    for _ in 0..50_000 {
        let pc0 = pc(&sys.core0);
        let pc1 = pc(&sys.core1);
        core0_at_prolog |= pc0 == target;
        core1_waiting |= wait.contains(&pc1) && sys.is_wfe_sleeping(1);
        if core0_at_prolog && core1_waiting {
            break;
        }
        assert!(
            sys.step_one(),
            "A{version} pc0={pc0:#x} pc1={pc1:#x}: {:?}",
            sys.halt_reason()
        );
    }
    assert!(
        core0_at_prolog,
        "A{version} core0 did not reach {target:#x}"
    );
    assert!(
        core1_waiting,
        "A{version} core1 did not wait in RCP salt loop"
    );
    sys.run_until(mimop::time::Tick(4_000_000));
    assert_eq!(
        sys.halt_reason(),
        Some("USB BOOTSEL boot (nsboot) is not modelled"),
        "A{version} pc0={:#x}",
        pc(&sys.core0)
    );
}

#[test]
fn real_rom_secure_self_checks() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let selected_version = BootRom::new(std::fs::read(&path).unwrap())
        .unwrap()
        .version();
    match selected_version {
        2 => run(2, path, 0x3760, 0x100..=0x11a),
        3 => run(3, path, 0x3864, 0x1e0..=0x1f2),
        4 => run(4, path, 0x38a4, 0x1c4..=0x1d6),
        _ => panic!("unsupported ROM version"),
    }
    // Optional sibling images extend the selected ROM's version coverage.
    for (version, name, target, wait) in [
        (2, "MIMOP_RP2350_BOOTROM_A2", 0x3760, 0x100..=0x11a),
        (3, "MIMOP_RP2350_BOOTROM_A3", 0x3864, 0x1e0..=0x1f2),
    ] {
        if version == selected_version {
            continue;
        }
        if let Some(path) = std::env::var_os(name) {
            run(version, path.into(), target, wait);
        } else {
            eprintln!("skip A{version}: {name} unset");
        }
    }
}

#[test]
fn real_rom_reaches_flash_boot() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let supplied_version = BootRom::new(std::fs::read(&path).unwrap())
        .unwrap()
        .version();
    let (supplied_target, supplied_vector, supplied_sleep) = match supplied_version {
        2 => (0x3d6c, 0x11e, 0xda),
        3 => (0x3dbc, 0x1f4, 0x1ba),
        4 => (0x3dda, 0x1d8, 0x19e),
        _ => panic!("unsupported ROM version"),
    };
    for (version, path, target, core1_vector, core1_sleep) in [
        (
            supplied_version,
            path,
            supplied_target,
            supplied_vector,
            supplied_sleep,
        ),
        (
            3,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            0x3dbc,
            0x1f4,
            0x1ba,
        ),
        (
            2,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A2")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            0x3d6c,
            0x11e,
            0xda,
        ),
    ] {
        if !path.exists() {
            continue;
        }
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rom.version(), version);
        let stepping = match version {
            2 => "A2",
            3 => "A3",
            _ => "A4",
        };
        let variant = mimop_rp2350::errata::REGISTRY
            .variant(stepping, "QFN60")
            .unwrap();
        let mut prior_trace = None;
        for replay in 0..2 {
            let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
            sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
            let mut trace = Vec::new();
            let mut visited_vector = false;
            for _ in 0..2_000_000 {
                let pc0 = pc(&sys.core0);
                let pc1 = pc(&sys.core1);
                trace.push((pc0, pc1, sys.current_tick.0));
                visited_vector |= pc1 == core1_vector;
                if pc0 == target {
                    break;
                }
                assert!(
                    sys.step_one(),
                    "A{version} pc={pc0:#x} pc1={pc1:#x} rcp={:?}: {:?}",
                    sys.rcp,
                    sys.halt_reason()
                );
            }
            assert_eq!(
                pc(&sys.core0),
                target,
                "A{version} did not reach flash boot"
            );
            assert!(visited_vector, "A{version} core1 did not reach FIFO wait");
            assert_eq!(pc(&sys.core1), core1_sleep);
            assert!(sys.is_wfe_sleeping(1));
            assert!(sys.rcp.cores[1].salt_valid);
            if replay == 0 {
                eprintln!(
                    "A{version}: flash_boot after {} steps, {} ticks",
                    trace.len() - 1,
                    sys.current_tick.0
                );
                for _ in 0..50_000 {
                    if !sys.step_one() {
                        break;
                    }
                }
                assert!(
                    sys.periph.qmi.as_ref().unwrap().generation() > 0,
                    "A{version} did not configure QMI"
                );
                assert_eq!(sys.halt_reason(), None, "A{version} QMI scan faulted");
            }
            if let Some(prior) = &prior_trace {
                assert_eq!(&trace, prior, "A{version} replay differs");
            }
            prior_trace = Some(trace);
        }
    }
}

#[test]
fn real_rom_bootsel_halts_explicitly() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let supplied_version = BootRom::new(std::fs::read(&path).unwrap())
        .unwrap()
        .version();
    let supplied_stepping = match supplied_version {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => panic!("unsupported ROM version"),
    };
    for (version, path, stepping) in [
        (supplied_version, path, supplied_stepping),
        (
            3,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            "A3",
        ),
        (
            2,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A2")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            "A2",
        ),
    ] {
        if !path.exists() {
            continue;
        }
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rom.version(), version);
        let variant = mimop_rp2350::errata::REGISTRY
            .variant(stepping, "QFN60")
            .unwrap();
        let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
        sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        sys.set_bootsel(true);
        for _ in 0..2_000_000 {
            if !sys.step_one() {
                break;
            }
        }
        assert_eq!(
            sys.halt_reason(),
            Some("USB BOOTSEL boot (nsboot) is not modelled"),
            "A{version} pc0={:#x}",
            pc(&sys.core0)
        );
    }
}

#[test]
fn real_rom_scans_sdk_image_and_enters_secure_arm() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(images) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let elf = &images.hello_serial;
    let expected = mimop_rp2350::image_def::boot_target_in_elf(elf, 4 * 1024 * 1024).unwrap();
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
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys.load_elf(elf).unwrap();
    for steps in 0..2_000_000 {
        if pc(&sys.core0) == expected.pc {
            let CpuCore::Arm(state) = &sys.core0 else {
                unreachable!()
            };
            assert_eq!(state.reg.sp_main(), expected.sp);
            assert_eq!(state.reg.msplim, expected.msplim.unwrap_or(0));
            assert_eq!(sys.scs0.vtor(), expected.vtor);
            eprintln!(
                "{stepping:?}: app entry after {steps} steps, {} ticks",
                sys.current_tick.0
            );
            return;
        }
        assert!(
            sys.step_one(),
            "step {steps} pc={:#x} qmi={:?}: {:?}",
            pc(&sys.core0),
            sys.periph.qmi.as_mut().map(|q| q.read(0)),
            sys.halt_reason()
        );
    }
    panic!("ROM did not launch image; pc={:#x}", pc(&sys.core0));
}

#[test]
fn real_rom_sdk_hello_serial_reaches_first_uart_byte() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(images) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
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
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    let target =
        mimop_rp2350::image_def::boot_target_in_elf(&images.hello_serial, 4 * 1024 * 1024).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys.load_elf(&images.hello_serial).unwrap();
    let mut entry = None;
    for steps in 0..5_000_000 {
        if entry.is_none() && pc(&sys.core0) == target.pc {
            entry = Some((steps, sys.current_tick.0));
        }
        assert!(
            sys.step_one(),
            "step {steps} pc={:#x}: {:?}",
            pc(&sys.core0),
            sys.halt_reason()
        );
        let bytes = sys.periph.uart0.drain_tx();
        if !bytes.is_empty() {
            assert_eq!(bytes[0], b'H');
            assert!(
                sys.leniencies()
                    .contains(&mimop_rp2350::leniency::Leniency::XipCacheUnmodelled)
            );
            eprintln!(
                "{stepping:?}: app entry {:?}, first UART byte after {steps} steps, {} ticks",
                entry.unwrap(),
                sys.current_tick.0
            );
            return;
        }
    }
    panic!(
        "first UART byte absent; app entry {entry:?}, pc={:#x}",
        pc(&sys.core0)
    );
}

#[test]
fn rom_flash_watchdog_and_debug_reset_restore_secure_rom_cores() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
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
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom.clone())).unwrap();
    sys.periph.sysctrl.psm.write(
        8,
        (1 << 23) | (1 << 24),
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    if let CpuCore::Arm(state) = &mut sys.core0 {
        state.reg.set_pc(0x2000_0100);
    }
    for reset in [false, true] {
        if reset {
            sys.debug_reset();
        } else {
            sys.inject_watchdog_reset();
        }
        for core in [&sys.core0, &sys.core1] {
            let CpuCore::Arm(state) = core else {
                unreachable!()
            };
            assert_eq!(state.reg.pc(), rom.reset_pc());
            assert_eq!(state.reg.sp_main(), rom.initial_sp_word() & !3);
            assert!(state.coproc.security.is_some());
        }
        assert!(sys.scs0.sau.is_some());
        assert!(sys.scs1.sau.is_some());
        assert_eq!(sys.scs0.ns_mpu.read(mimop_rp2350::mpu::reg::CTRL), 0);
        assert_eq!(sys.scs1.ns_mpu.read(mimop_rp2350::mpu::reg::CTRL), 0);
        assert!(sys.core1_is_running());
    }
}

#[test]
fn rom_flash_watchdog_full_psm_resets_rom_domains_but_keeps_flash_array() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    for software_trigger in [false, true] {
        let mut sys = system_with_rom(rom.clone());
        let normal = mimop_rp_common::write_kind::WriteKind::Normal;
        sys.periph.sysctrl.psm.write(8, 1, normal);
        sys.periph
            .sysctrl
            .rom
            .powman
            .write(0xd0, 0x1234_5678, normal);
        sys.periph
            .sysctrl
            .rom
            .rosc
            .write(0x0, 0x5afe_0001, normal, 0);
        sys.periph
            .qmi
            .as_mut()
            .unwrap()
            .write(0x14, 0x6b, sys.bus.xip_mut().as_mut_slice());
        sys.bus.xip_mut().load(0x1000_0100, &[0x42]);
        for scs in [&mut sys.scs0, &mut sys.scs1] {
            scs.sau.as_mut().unwrap().write(0xdd0, 1);
            scs.ns_mpu.write(mimop_rp2350::mpu::reg::CTRL, 1);
        }
        for mpu in [&mut sys.mpu0, &mut sys.mpu1] {
            mpu.write(mimop_rp2350::mpu::reg::CTRL, 1);
        }
        if software_trigger {
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0xe7feu16.to_le_bytes());
            for core in [&mut sys.core0, &mut sys.core1] {
                let CpuCore::Arm(state) = core else {
                    unreachable!()
                };
                state.reg.set_pc(0x2000_0100);
                state.reg.set_sp_main(0x2008_0000);
            }
            sys.mpu0.write(mimop_rp2350::mpu::reg::CTRL, 0);
            sys.mpu1.write(mimop_rp2350::mpu::reg::CTRL, 0);
            sys.periph.sysctrl.watchdog.write(
                0,
                1 << 31,
                mimop_rp_common::write_kind::WriteKind::Set,
                sys.current_tick.0,
            );
            for _ in 0..4 {
                assert!(sys.step_one(), "{:?}", sys.halt_reason());
                if sys.scs0.sau.as_ref().unwrap().read(0xdd0) == 0 {
                    break;
                }
            }
        } else {
            sys.inject_watchdog_reset();
        }
        for core in [&sys.core0, &sys.core1] {
            let CpuCore::Arm(state) = core else {
                unreachable!()
            };
            assert_eq!(state.reg.pc(), rom.reset_pc());
            assert!(state.coproc.security.is_some());
        }
        for scs in [&sys.scs0, &sys.scs1] {
            assert_eq!(scs.sau.as_ref().unwrap().read(0xdd0), 0);
            assert_eq!(scs.ns_mpu.read(mimop_rp2350::mpu::reg::CTRL), 0);
        }
        for mpu in [&sys.mpu0, &sys.mpu1] {
            assert_eq!(mpu.read(mimop_rp2350::mpu::reg::CTRL), 0);
        }
        assert_eq!(sys.periph.sysctrl.rom.powman.read(0xd0), 0x1234_5678);
        assert_eq!(
            sys.periph.qmi.as_mut().unwrap().read(0x14),
            mimop_rp2350::qmi::Qmi::default().read(0x14)
        );
        assert_eq!(sys.bus.xip().read8(0x1000_0100), Some(0x42));
    }
}

#[test]
fn rom_flash_aircr_sysresetreq_resets_only_requesting_core() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = system_with_rom(rom.clone());
    sys.load_elf(&fw.hello_serial).unwrap();
    let target =
        mimop_rp2350::image_def::boot_target_in_elf(&fw.hello_serial, 4 * 1024 * 1024).unwrap();
    for _ in 0..200_000 {
        if pc(&sys.core0) == target.pc {
            break;
        }
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(pc(&sys.core0), target.pc);
    assert!(sys.core1_is_running());
    assert_ne!(pc(&sys.core1), rom.reset_pc());
    let code = [0x4801u16, 0x4902, 0x6001, 0xe7fe];
    let mut bytes = Vec::new();
    for halfword in code {
        bytes.extend_from_slice(&halfword.to_le_bytes());
    }
    bytes.extend_from_slice(&0xe000_ed0cu32.to_le_bytes());
    bytes.extend_from_slice(&0x05fa_0004u32.to_le_bytes());
    sys.bus.sram_mut().load(0x2000_0100, &bytes);
    sys.mpu0.write(mimop_rp2350::mpu::reg::CTRL, 0);
    let CpuCore::Arm(core0) = &mut sys.core0 else {
        unreachable!()
    };
    core0.reg.set_pc(0x2000_0100);
    core0.reg.set_sp_main(0x2008_0000);
    core0.reg.msplim = 0;
    for _ in 0..3 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(pc(&sys.core0), rom.reset_pc());
    assert_ne!(pc(&sys.core1), rom.reset_pc());
    assert!(!sys.scs0.sysresetreq);

    sys.mpu1.write(mimop_rp2350::mpu::reg::CTRL, 0);
    let CpuCore::Arm(core1) = &mut sys.core1 else {
        unreachable!()
    };
    core1.reg.set_pc(0x2000_0100);
    core1.reg.set_sp_main(0x2008_0000);
    core1.reg.msplim = 0;
    sys.signal_event(1);
    // The sleeping core first has to get its clock back.
    for _ in 0..20 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
        if pc(&sys.core1) == rom.reset_pc() {
            break;
        }
    }
    assert_eq!(pc(&sys.core1), rom.reset_pc());
    assert_ne!(pc(&sys.core0), rom.reset_pc());
    assert!(!sys.scs1.sysresetreq);
}

#[test]
fn rom_flash_leniencies_follow_actual_trng_use() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = system_with_rom(rom);
    assert!(
        !sys.leniencies()
            .contains(&mimop_rp2350::leniency::Leniency::RomLookupIgnoresSecurity)
    );
    assert!(
        !sys.leniencies()
            .contains(&mimop_rp2350::leniency::Leniency::DeterministicTrng)
    );
    mimop_rp2350::sysctrl::read_mut(&mut sys.periph, 0x400f_0114, 0).unwrap();
    assert!(
        sys.leniencies()
            .contains(&mimop_rp2350::leniency::Leniency::DeterministicTrng)
    );
}

#[test]
fn real_rom_watchdog_reboots_flash_image() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let mut sys = system_with_rom(rom.clone());
    sys.load_elf(&fw.hello_serial).unwrap();
    for _ in 0..200_000 {
        if pc(&sys.core0) >= 0x1000_0000 {
            break;
        }
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    sys.periph.sysctrl.psm.write(
        8,
        (1 << 23) | (1 << 24),
        mimop_rp_common::write_kind::WriteKind::Normal,
    );
    sys.inject_watchdog_reset();
    assert_eq!(pc(&sys.core0), rom.reset_pc());
    let target =
        mimop_rp2350::image_def::boot_target_in_elf(&fw.hello_serial, 4 * 1024 * 1024).unwrap();
    for steps in 0..200_000 {
        if pc(&sys.core0) == target.pc {
            eprintln!(
                "watchdog re-entered app after {steps} steps, {} ticks",
                sys.current_tick.0
            );
            return;
        }
        assert!(
            sys.step_one(),
            "step {steps} pc={:#x}: {:?}",
            pc(&sys.core0),
            sys.halt_reason()
        );
    }
    panic!("watchdog reset did not boot flash image");
}

#[test]
fn real_rom_sdk_flash_program_uses_flash_rom_functions() {
    rom_flash_program(false);
}

/// RP2350 §4.4.1. ROM maintenance must make programmed bytes visible with clean fills enabled.
#[test]
fn exact_rom_flash_program_when_supplied() {
    rom_flash_program(true);
}

fn rom_flash_program(exact: bool) {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(fw) = mimop_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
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
    let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
    sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
    sys.load_elf(&fw.flash_program).unwrap();
    sys.configure_xip_cache(exact, false);
    let mut output = Vec::new();
    while sys.current_tick.0 < 100_000_000 {
        sys.run_until(mimop::time::Tick(sys.current_tick.0 + 150_000));
        output.extend(sys.periph.uart0.drain_tx());
        if sys.is_halted() {
            // The CPU may stop while the last UART frame is still on the wire.
            while let Some(due) = sys.periph.uart0.next_tx_due(sys.current_tick.0) {
                sys.periph.uart0.commit_due_tx(due);
                output.extend(sys.periph.uart0.drain_tx());
            }
        }
        if output
            .windows(b"Programming successful!".len())
            .any(|w| w == b"Programming successful!")
        {
            assert!(
                sys.bus.flash_array_mut().as_slice()[0x40000..0x40100]
                    .iter()
                    .any(|&v| v != 0xff)
            );
            return;
        }
        assert!(
            !sys.is_halted(),
            "flash_program stopped at {:#x}: {:?}; UART tail={:?}",
            pc(&sys.core0),
            sys.halt_reason(),
            &output[output.len().saturating_sub(100)..]
        );
    }
    panic!(
        "flash_program did not finish; UART tail={:?}",
        &output[output.len().saturating_sub(150)..]
    );
}

#[test]
fn real_rom_erased_flash_falls_back_to_nsboot() {
    let Some(path) = mimop_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let supplied_version = BootRom::new(std::fs::read(&path).unwrap())
        .unwrap()
        .version();
    let supplied_stepping = match supplied_version {
        2 => "A2",
        3 => "A3",
        4 => "A4",
        _ => panic!("unsupported ROM version"),
    };
    for (version, path, stepping) in [
        (supplied_version, path, supplied_stepping),
        (
            3,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            "A3",
        ),
        (
            2,
            std::env::var_os("MIMOP_RP2350_BOOTROM_A2")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            "A2",
        ),
    ] {
        if !path.exists() {
            continue;
        }
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rom.version(), version);
        let variant = mimop_rp2350::errata::REGISTRY
            .variant(stepping, "QFN60")
            .unwrap();
        let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
        sys.set_boot_mode(BootMode::RomFlash(rom)).unwrap();
        for _ in 0..5_000_000 {
            if !sys.step_one() {
                break;
            }
        }
        assert_eq!(
            sys.halt_reason(),
            Some("USB BOOTSEL boot (nsboot) is not modelled"),
            "{stepping:?} pc={:#x}",
            pc(&sys.core0)
        );
    }
}

#[test]
fn direct_elf_maps_both_qmi_fifo_addresses() {
    for (address, readable) in [
        (0x5050_0004, true),
        (0x5050_0008, true),
        (0x5050_000c, false),
    ] {
        let mut sys = Rp2350System::new();
        sys.bus
            .sram_mut()
            .load(0x2000_0100, &0x6808u16.to_le_bytes());
        if let CpuCore::Arm(cpu) = &mut sys.core0 {
            cpu.reg.set_pc(0x2000_0100);
            cpu.reg.set_sp_main(0x2008_0000);
            cpu.reg.r[1] = address;
        }
        assert_eq!(sys.step_one(), readable, "{address:#x}");
        let unmapped = sys.halt_reason().is_some_and(|r| r.contains("Unmapped"));
        assert_eq!(unmapped, !readable, "{address:#x}: {:?}", sys.halt_reason());
    }
}
