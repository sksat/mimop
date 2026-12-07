use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};

#[test]
fn default_payload_hash() {
    assert_eq!(essiun_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 1);
    let bytes = Atmega328pSystem::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "72608b1a262b022f38d83d2e6a48071b00fd62e5de059a601e5c0bf8e1988532",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(essiun_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 1);
    let mut system = Atmega328pSystem::new();
    for (addr, word) in [(0, 0xef0f_u16), (2, 0xb904), (4, 0xcfff)] {
        system.load_flash(addr, &word.to_le_bytes());
    }
    system.run_until(essiun_core::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "e3efe90655886df9df82c7cf13f405b1368ea6dacea69d21e8baa729aefd183c",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
