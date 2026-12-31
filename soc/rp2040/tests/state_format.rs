use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_rp2040::system::Rp2040System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 20);
    let bytes = Rp2040System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "e890e6f5812502139c6ba087292760030e5298653e716a85982e93306c54f14e",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 20);
    let mut system = Rp2040System::new();
    let base = 0x2000_0100;
    system.bus.sram_mut().load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
    system.core0.cpu.pc = base;
    system.run_until(mimop::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "17ac971f2fe69fc231ece4fe34b2862368451e58b82f6b7f640acaea3fed2b26",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 20);
    let mut system = Rp2040System::new();
    system.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
    system
        .bus
        .sram_mut()
        .load(0x2000_0100, &0x6008u16.to_le_bytes());
    system.core0.cpu.sp_main = 0x2004_2000;
    system.core0.cpu.pc = 0x2000_0100;
    system.core0.cpu.r[0] = 0x1234_5678;
    system.core0.cpu.r[1] = 0x4006_c000;
    system.step_one();
    system
        .bus
        .sram_mut()
        .load(0x2000_0100, &0x6808u16.to_le_bytes());
    system.core0.cpu.pc = 0x2000_0100;
    system.core0.cpu.r[1] = 0x4006_c004;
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
        hash, "619b426b27b88e29e80531e851a6c3c1ed4d999beeca1f6b4381733e5bc214a3",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
