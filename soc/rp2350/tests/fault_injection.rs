use essiun_core::board_io::InputError;
use essiun_core::state::SaveState;
use essiun_rp2350::system::{Arch, ArchSel, CpuCore, Rp2350System};

#[test]
fn register_xor_is_seen_by_next_instruction_and_rejects_riscv() {
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(0x2000_0000, &[0x01, 0x30]);
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        panic!("ARM core expected")
    };
    cpu.reg.set_pc(0x2000_0000);
    cpu.reg.r[0] = 5;
    sys.inject_reg_xor(0, "r0", 1).unwrap();
    assert!(sys.step_one());
    let CpuCore::Arm(cpu) = &sys.core0 else {
        panic!("ARM core expected")
    };
    assert_eq!(cpu.reg.r[0], 5);
    assert!(sys.inject_reg_xor(0, "sp", 1).is_err());

    let mut risc = Rp2350System::with_arch(ArchSel {
        core0: Arch::RiscV,
        core1: Arch::Arm,
    });
    assert!(
        matches!(risc.inject_reg_xor(0, "r0", 1), Err(InputError::Unsupported(s)) if s == "reg-xor on a RISC-V core")
    );
}

#[test]
fn flash_xor_changes_cached_instruction_and_survives_state() {
    let mut sys = Rp2350System::new();
    sys.bus
        .xip_mut()
        .load(0x1000_0100, &[0x01, 0x20, 0xfd, 0xe7]);
    let CpuCore::Arm(cpu) = &mut sys.core0 else {
        panic!("ARM core expected")
    };
    cpu.reg.set_pc(0x1000_0100);
    for _ in 0..3 {
        assert!(sys.step_one());
    }
    let CpuCore::Arm(cpu) = &sys.core0 else {
        panic!("ARM core expected")
    };
    assert_eq!(cpu.reg.r[0], 1);
    sys.inject_flash_xor(0x1000_0100, 2).unwrap();
    assert!(sys.step_one());
    assert!(sys.step_one());
    let CpuCore::Arm(cpu) = &sys.core0 else {
        panic!("ARM core expected")
    };
    assert_eq!(cpu.reg.r[0], 3);
    let saved = sys.save_state().unwrap();
    sys.inject_watchdog_reset();
    assert_eq!(sys.bus.xip().read8(0x1000_0100), Some(3));
    let mut restored = Rp2350System::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.bus.xip().read8(0x1000_0100), Some(3));
}
