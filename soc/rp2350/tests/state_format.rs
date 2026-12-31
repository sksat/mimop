use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_rp2350::system::Rp2350System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 23);
    let bytes = Rp2350System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "a840792671d61b2e8e4f3b14b51d65458eb70611176611b1b68c4b6b6869f6a8",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2350_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 23);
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
        hash, "f6c125a6f99c7532a388d877f7e1f7447e6ef2fc055bb5a7356752c0b4559126",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2350_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(mimop_rp2350::state::RP2350_STATE_SCHEMA_VERSION, 23);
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
        hash, "95ba05eaa5a7c364a677ea7a803e3924c8c1806f833a05dc1cb3f28cfd42eafc",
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
        "3472cdcd3dd3848de24c33ecd6cd30a24a38ad00be94db6382aa780bc02dbfd9"
    );
}
