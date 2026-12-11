use essiun_core::bus::MockBus;
use essiun_rp_common::errata::{Package, Rp2350Stepping, Stepping};
use essiun_rp2350::bootrom::{BootMode, BootRom};
use essiun_rp2350::cpu::CpuState;
use essiun_rp2350::cpu::ExecMode;
use essiun_rp2350::cpu::execute::{CpuError, execute_one};

#[test]
fn secure_cpu_banks_ns_sysm_and_handles_bxns() {
    let base = 0x2000_0000;
    let mut bus = MockBus::new(base, 0x100);
    for (offset, hw) in [(0, 0xf380u16), (2, 0x8888), (4, 0xf3ef), (6, 0x8188)] {
        bus.load(base + offset, &hw.to_le_bytes());
    }
    let mut state = CpuState::default();
    state.coproc.security_extension = true;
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
use essiun_rp2350::errata::{ChipVariant, ErrataConfig};
use essiun_rp2350::system::{CpuCore, Rp2350System};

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
        state.coproc.security_extension = true;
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
        CpuCore::RiscV => panic!("expected Arm"),
    }
}

fn run(version: u8, path: std::path::PathBuf, target: u32, wait: std::ops::RangeInclusive<u32>) {
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    assert_eq!(rom.version(), version);
    let stepping = match version {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => unreachable!(),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
    for _ in 0..50_000 {
        if !sys.step_one() {
            eprintln!(
                "A{version} first later halt at core0={:#x} core1={:#x}: {:?}",
                pc(&sys.core0),
                pc(&sys.core1),
                sys.halt_reason()
            );
            return;
        }
    }
    eprintln!("A{version} first later halt: none within 50,000 steps");
}

#[test]
fn real_rom_secure_self_checks() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    run(4, path, 0x38a4, 0x1c4..=0x1d6);
    // A2/A3 are opt-in sibling paths, so CI needs only the A4 fixture.
    for (version, name, target, wait) in [
        (2, "ESSIUN_RP2350_BOOTROM_A2", 0x3760, 0x100..=0x11a),
        (3, "ESSIUN_RP2350_BOOTROM_A3", 0x3864, 0x1e0..=0x1f2),
    ] {
        if let Some(path) = std::env::var_os(name) {
            run(version, path.into(), target, wait);
        } else {
            eprintln!("skip A{version}: {name} unset");
        }
    }
}

#[test]
fn real_rom_reaches_flash_boot() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    for (version, path, target, core1_vector, core1_sleep) in [
        (4, path, 0x3dda, 0x1d8, 0x19e),
        (
            3,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            0x3dbc,
            0x1f4,
            0x1ba,
        ),
        (
            2,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A2")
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
            2 => Rp2350Stepping::A2,
            3 => Rp2350Stepping::A3,
            _ => Rp2350Stepping::A4,
        };
        let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    for (version, path, stepping) in [
        (4, path, Rp2350Stepping::A4),
        (
            3,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            Rp2350Stepping::A3,
        ),
        (
            2,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A2")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            Rp2350Stepping::A2,
        ),
    ] {
        if !path.exists() {
            continue;
        }
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rom.version(), version);
        let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    let Some(images) = essiun_testkit::firmware::build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR"))
    else {
        return;
    };
    let elf = &images.hello_serial;
    let expected = essiun_rp2350::image_def::boot_target_in_elf(elf, 4 * 1024 * 1024).unwrap();
    let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
    let stepping = match rom.version() {
        2 => Rp2350Stepping::A2,
        3 => Rp2350Stepping::A3,
        4 => Rp2350Stepping::A4,
        _ => panic!("unsupported ROM version"),
    };
    let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
fn real_rom_erased_flash_falls_back_to_nsboot() {
    let Some(path) = essiun_testkit::bootrom::supplied_rp2350_rom() else {
        return;
    };
    for (version, path, stepping) in [
        (4, path, Rp2350Stepping::A4),
        (
            3,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A3")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            Rp2350Stepping::A3,
        ),
        (
            2,
            std::env::var_os("ESSIUN_RP2350_BOOTROM_A2")
                .map(std::path::PathBuf::from)
                .unwrap_or_default(),
            Rp2350Stepping::A2,
        ),
    ] {
        if !path.exists() {
            continue;
        }
        let rom = BootRom::new(std::fs::read(path).unwrap()).unwrap();
        assert_eq!(rom.version(), version);
        let variant = ChipVariant::new(Stepping::Rp2350(stepping), Package::Qfn60).unwrap();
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
fn direct_elf_keeps_rom_only_mmio_unmapped() {
    for address in [
        0x4006_0000,
        0x4010_0000,
        0x400f_0104,
        0x400f_8000,
        0x4012_0124,
        0x4013_c000,
        0x400e_8000,
        0x4015_8000,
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
        assert!(!sys.step_one(), "{address:#x} unexpectedly mapped");
        assert!(
            sys.halt_reason().unwrap().contains("Unmapped"),
            "{address:#x}: {:?}",
            sys.halt_reason()
        );
    }
}
