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
        Err(CpuError::NonSecureExecution)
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
        Err(CpuError::NonSecureExecution)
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
