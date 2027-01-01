use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_rp2040::system::Rp2040System;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 22);
    let bytes = Rp2040System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "00d68cc2269e03c78acb88f69c077e1b8251005054044afac9a835bcb81b7920",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 22);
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
        hash, "60097501b46a2971db03f9f9d81937d09387a9f0909b9661587a1501ffeebd70",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn lenient_payload_hash() {
    assert_eq!(mimop_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 22);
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
        hash, "5a234feee6c14dee8e118ef0f805b7bf9a7e256141414c73899a8a5ecc933865",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
