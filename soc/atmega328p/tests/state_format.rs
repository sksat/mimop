use mimop::state::{SaveState, firmware_fingerprint, state_payload_bytes};
use mimop_atmega328p::system::Atmega328pSystem;

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 5);
    let bytes = Atmega328pSystem::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "557be1db70473ccd6c13508ed97c0023eb91f157d7496033b241576b658766ec",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 5);
    let mut system = Atmega328pSystem::new();
    for (addr, word) in [(0, 0xef0f_u16), (2, 0xb904), (4, 0xcfff)] {
        system.load_flash(addr, &word.to_le_bytes());
    }
    system.run_until(mimop::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "c5694ed260e3b6f7c2361d8d5f4a861700eeb02842080624ffbe33ea83ab85a5",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
