use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_rp2350::system::Rp2350System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 25);
    let bytes = Rp2350System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "08bfb1e3f3eec9aad5ed65cfbad66e3bedefd10e127d2a297ce17c78b2f9c93f",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2350_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 25);
    let mut system = Rp2350System::new();
    let base = 0x2000_0100;
    system.bus.sram_mut().load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
    if let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut system.core0 {
        cpu.reg.set_pc(base);
        cpu.reg.set_sp_main(0x2008_0000);
    }
    system.run_until(mimop::time::Tick(100));
    system.signal_event(0);
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "274de29c72ffdb4655be366fd1f1f2162034b59955d6b14ffd91c559d1bf54be",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2350_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 25);
    let mut system = Rp2350System::new();
    system.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
    system
        .bus
        .sram_mut()
        .load(0x2000_0100, &0x6008u16.to_le_bytes());
    if let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut system.core0 {
        cpu.reg.set_pc(0x2000_0100);
        cpu.reg.set_sp_main(0x2008_0000);
        cpu.reg.r[0] = 0x1234_5678;
        cpu.reg.r[1] = 0x4016_0000;
    }
    system.step_one();
    system
        .bus
        .sram_mut()
        .load(0x2000_0100, &0x6808u16.to_le_bytes());
    if let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut system.core0 {
        cpu.reg.set_pc(0x2000_0100);
        cpu.reg.r[1] = 0x4016_0004;
    }
    system.step_one();
    let warnings = system.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("first access: write"))
    );
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("first access: read"))
    );
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "1955ec5c88e9673892099b2848357c34def05508db7e20c5719dfe6180885281",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2350_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn scr_is_per_core_and_survives_restore_until_reset() {
    let mut sys = Rp2350System::new();
    sys.scs0.write(0xd10, 0x12);
    sys.scs1.write(0xd10, 0x0c);
    let mut restored = Rp2350System::new();
    restored.restore_state(&sys.save_state().unwrap()).unwrap();
    assert_eq!(restored.scs0.read(0xd10), 0x12);
    assert_eq!(restored.scs1.read(0xd10), 0x0c);
    restored.launch_core1(0x2000_0001, 0x2007_0000, 0);
    assert_eq!(restored.scs0.read(0xd10), 0x12);
    assert_eq!(restored.scs1.read(0xd10), 0);
}

#[test]
fn hazard3_payload_hash() {
    use mimop_rp2350::system::{Arch, ArchSel, CpuCore};
    let mut s = Rp2350System::with_arch(ArchSel {
        core0: Arch::RiscV,
        core1: Arch::RiscV,
    });
    let CpuCore::RiscV(h) = &mut s.core0 else {
        unreachable!()
    };
    h.set_pc(0x2000_0000);
    h.set_reg(10, 0x2000_1000);
    s.bus
        .sram_mut()
        .load(0x2000_0000, &0x100525afu32.to_le_bytes());
    assert!(s.step_one());
    let bytes = s.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash,
        "7e245c74b6df994e94362572255b6f13ad6ef2b17468417284b8f96241a504bb"
    );
}
