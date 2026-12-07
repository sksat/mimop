use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_rp2040::system::Rp2040System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 1);
    let bytes = Rp2040System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c9a0e6a37e89f124702f004c6e3d5380027f7568b6cadf1a0bd44bcdda368c55",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 1);
    let mut system = Rp2040System::new();
    let base = 0x2000_0100;
    system.bus.sram_mut().load(base, &[0x40, 0x1c, 0xfd, 0xe7]);
    system.core0.cpu.pc = base;
    system.run_until(essiun_core::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "ac372b14d0dacbc41fea2ea93087087d62c5c99a5d96b9d8eaef39dac31c9c1a",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
