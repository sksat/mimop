use essiun_core::bus::{BusAccessor, BusError};
use essiun_stm32f411::{bus::Stm32f411Bus, cpu_bus::CpuBus, scs::Scs};

#[test]
fn implemented_and_reserved_irq_registers() {
    let mut scs = Scs::new();
    let mut bus = Stm32f411Bus::new(None);
    let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
    cpu.write32(&(), 0xe000_e100, u32::MAX).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e100).unwrap(), 0xff87_ffff);
    cpu.write32(&(), 0xe000_e180, 1).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e100).unwrap() & 1, 0);
    cpu.write32(&(), 0xe000_e200, 3).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e200).unwrap() & 3, 3);
    cpu.write32(&(), 0xe000_e280, 1).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e200).unwrap() & 3, 2);
    cpu.write32(&(), 0xe000_e300, u32::MAX).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e300).unwrap(), 0);
    assert_eq!(cpu.read32(&(), 0xe000_e10c).unwrap(), 0);
}

#[test]
fn priority_lanes_and_stir_privilege() {
    let mut scs = Scs::new();
    let mut bus = Stm32f411Bus::new(None);
    let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
    cpu.write8(&(), 0xe000_e400, 0xff).unwrap();
    assert_eq!(cpu.read8(&(), 0xe000_e400), Ok(0xf0));
    cpu.write16(&(), 0xe000_e402, 0xa5ff).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e400), Ok(0xa0f0_00f0));
    cpu.write32(&(), 0xe000_ef00, 1).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e200).unwrap() & 2, 2);
    cpu.privileged = false;
    assert!(matches!(
        cpu.write32(&(), 0xe000_ef00, 2),
        Err(BusError::PrivilegeViolation { .. })
    ));
    cpu.privileged = true;
    cpu.write32(&(), 0xe000_ed14, 0x202).unwrap();
    cpu.privileged = false;
    cpu.write32(&(), 0xe000_ef00, 2).unwrap();
    assert_eq!(
        cpu.read32(&(), 0xe000_e200),
        Err(BusError::PrivilegeViolation {
            address: 0xe000_e200
        })
    );
}

#[test]
fn scb_status_latches_and_unsupported_requests() {
    let mut scs = Scs::new();
    scs.write(0xe000_ed08, u32::MAX).unwrap();
    assert_eq!(scs.read(0xe000_ed08), Ok(0x3fff_fe00));
    scs.write(0xe000_ed04, (1 << 28) | (1 << 26)).unwrap();
    assert_eq!(
        scs.read(0xe000_ed04).unwrap() & ((1 << 28) | (1 << 26)),
        (1 << 28) | (1 << 26)
    );
    assert_eq!((scs.read(0xe000_ed04).unwrap() >> 12) & 0x1ff, 14);
    assert_ne!(scs.read(0xe000_ed04).unwrap() & (1 << 28), 0);
    scs.write(0xe000_ed04, (1 << 27) | (1 << 25)).unwrap();
    assert_eq!(scs.read(0xe000_ed04).unwrap() & ((1 << 28) | (1 << 26)), 0);
    scs.write(0xe000_ed14, 0).unwrap();
    assert!(scs.take_unsupported().is_some());
    scs.write(0xe000_ed0c, 0x05fa_0001).unwrap();
    assert!(scs.take_unsupported().is_some());
}

fn store_program(address: u32, value: u32) -> essiun_stm32f411::system::Stm32f411System {
    use essiun_stm32f411::system::Stm32f411System;
    let mut sys = Stm32f411System::new(None);
    let mut image = [0xff; 10];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6008u16.to_le_bytes());
    sys.bus_mut().load_flash(0, &image);
    sys.reset().unwrap();
    sys.cpu_mut().r[0] = value;
    sys.cpu_mut().r[1] = address;
    sys
}

#[test]
fn pending_enabled_irq_and_unsupported_scb_writes() {
    let mut irq = store_program(0xe000_e200, 1);
    irq.cpu_write32(0xe000_e100, 1).unwrap();
    assert!(irq.step_one());
    assert_eq!(irq.snapshot().scs.nvic_pending[0] & 1, 1);
    for (address, value, reason) in [
        (0xe000_ed14, 0, "CCR.STKALIGN=0"),
        (0xe000_ed0c, 0x05fa_0001, "AIRCR debug reset"),
    ] {
        let mut sys = store_program(address, value);
        assert!(!sys.step_one());
        assert!(sys.halt_reason().unwrap().contains(reason));
    }
}

#[test]
fn reset_clears_nvic_and_system_pending_state() {
    let mut sys = store_program(0xe000_e200, 1);
    sys.cpu_write32(0xe000_e100, 1).unwrap();
    sys.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert_ne!(sys.snapshot().scs.nvic_enabled[0], 0);
    assert_ne!(sys.snapshot().scs.icsr & (1 << 28), 0);
    sys.reset().unwrap();
    assert_eq!(sys.snapshot().scs.nvic_enabled, [0; 3]);
    assert_eq!(sys.snapshot().scs.icsr & (1 << 28), 0);
}

#[test]
fn shcsr_and_icsr_active_bookkeeping() {
    let mut scs = Scs::new();
    scs.write(0xe000_ed24, u32::MAX).unwrap();
    assert_eq!(scs.read(0xe000_ed24), Ok(0x0007_fd8b));
    scs.write(0xe000_ed24, 0).unwrap();
    scs.set_vectactive(15);
    scs.set_system_active(15, true);
    assert_eq!(scs.read(0xe000_ed04).unwrap() & 0x1ff, 15);
    assert_ne!(scs.read(0xe000_ed04).unwrap() & (1 << 11), 0);
    scs.set_system_active(14, true);
    assert_eq!(scs.read(0xe000_ed04).unwrap() & (1 << 11), 0);
}

#[test]
fn arbitration_queries_and_level_latch() {
    use essiun_stm32f411::nvic::Nvic;
    let mut nvic = Nvic::new();
    nvic.write(0xe000_e100, 3).unwrap();
    nvic.write(0xe000_e400, 0x2020).unwrap();
    nvic.set_line(1, true);
    nvic.set_pending(0);
    assert_eq!(nvic.highest_pending_enabled(), Some((0, 0x20)));
    nvic.set_active(1, true);
    nvic.clear_pending(1);
    assert!(nvic.line_level(1));
    assert!(!nvic.is_pending(1));
    nvic.set_line(1, true);
    assert!(!nvic.is_pending(1));
    nvic.set_active(1, false);
    assert!(nvic.line_level(1));
    nvic.set_pending(19);
    assert!(!nvic.is_pending(19));
}

#[test]
fn reserved_priority_and_excess_registers_are_raz_wi() {
    let mut scs = Scs::new();
    let mut bus = Stm32f411Bus::new(None);
    let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
    cpu.write8(&(), 0xe000_e413, 0xff).unwrap();
    assert_eq!(cpu.read8(&(), 0xe000_e413), Ok(0));
    cpu.write32(&(), 0xe000_e458, u32::MAX).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e458), Ok(0));
    cpu.write32(&(), 0xe000_e10c, u32::MAX).unwrap();
    assert_eq!(cpu.read32(&(), 0xe000_e10c), Ok(0));
    assert!(matches!(
        cpu.write8(&(), 0xe000_e100, 1),
        Err(BusError::Unmapped { .. })
    ));
    assert!(matches!(
        cpu.read32(&(), 0xe000_ef00),
        Err(BusError::Unmapped { .. })
    ));
}

#[test]
fn nmi_and_systick_software_pends_latch() {
    for bit in [26, 31] {
        let mut sys = store_program(0xe000_ed04, 1 << bit);
        assert!(sys.step_one());
        assert_ne!(sys.snapshot().scs.icsr & (1 << bit), 0);
    }
}

#[test]
fn fpu_position_81_has_nvic_register_bits() {
    let mut nvic = essiun_stm32f411::nvic::Nvic::new();
    let bit = 1 << (81 - 64);
    nvic.write(0xe000_e108, bit).unwrap();
    nvic.write(0xe000_e208, bit).unwrap();
    assert_eq!(nvic.read(0xe000_e108).unwrap() & bit, bit);
    assert_eq!(nvic.read(0xe000_e208).unwrap() & bit, bit);
}

#[test]
fn mmfar_and_bfar_alias() {
    let mut scs = Scs::new();
    scs.write(0xe000_ed34, 0x1234).unwrap();
    assert_eq!(scs.read(0xe000_ed38), Ok(0x1234));
    scs.write(0xe000_ed38, 0x5678).unwrap();
    assert_eq!(scs.read(0xe000_ed34), Ok(0x5678));
}

#[test]
fn disabled_irq_is_raw_pending_without_vectpending() {
    // DDI 0403E B3.2.4: ISRPENDING is raw; VECTPENDING is eligible pending priority.
    let mut scs = Scs::new();
    scs.nvic.set_pending(0);
    let icsr = scs.read(0xe000_ed04).unwrap();
    assert_ne!(icsr & (1 << 22), 0);
    assert_eq!(icsr & (0x1ff << 12), 0);
}

#[test]
fn bfhfnmign_write_halts_as_unsupported() {
    let mut sys = store_program(0xe000_ed14, (1 << 9) | (1 << 8));
    assert!(!sys.step_one());
    assert!(sys.halt_reason().unwrap().contains("CCR.BFHFNMIGN"));
}

#[test]
fn pending_irq_snapshot_matches_batched_execution() {
    use essiun_core::time::Tick;
    let mut stepped = store_program(0xe000_e200, 1);
    let mut batched = store_program(0xe000_e200, 1);
    stepped.cpu_write32(0xe000_e100, 1).unwrap();
    batched.cpu_write32(0xe000_e100, 1).unwrap();
    stepped.step_one();
    batched.run_until(Tick(1));
    assert_eq!(stepped.snapshot(), batched.snapshot());
}
