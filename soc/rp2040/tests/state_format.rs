use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use essiun_rp2040::system::Rp2040System;

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 2);
    let bytes = Rp2040System::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "423502dcb36888e2bef5868ffdb8f04d3ddcb1b3cfdd94da93f7d276acc9cb22",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_rp2040::state::RP2040_STATE_SCHEMA_VERSION, 2);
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
        hash, "30eba18150110fbcf7f2cb5640f5034a10c82ca0fabd844f908fd1df0c6e11dd",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump RP2040_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
