use mimop_atmega328p::system::Atmega328pSystem;
use mimop_core::state::{SaveState, firmware_fingerprint, state_payload_bytes};

#[test]
fn default_payload_hash() {
    assert_eq!(mimop_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 2);
    let bytes = Atmega328pSystem::new().save_state().unwrap();
    let payload = state_payload_bytes(&bytes).unwrap();
    let hash = firmware_fingerprint(&payload)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "97f03e13a6653704b8d7b5c928a553f3d14a7709ed5bdf4e759f0a7c4471cfdc",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}

#[test]
fn exercised_payload_hash() {
    assert_eq!(mimop_atmega328p::state::ATMEGA328P_STATE_SCHEMA_VERSION, 2);
    let mut system = Atmega328pSystem::new();
    for (addr, word) in [(0, 0xef0f_u16), (2, 0xb904), (4, 0xcfff)] {
        system.load_flash(addr, &word.to_le_bytes());
    }
    system.run_until(mimop_core::time::Tick(100));
    let bytes = system.save_state().unwrap();
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "130428d422b844fd2331225ca153014b65bc7417f4250a16de57a2cd95458eb8",
        "the saved-state payload changed. If the layout (fields, order, types) changed, bump ATMEGA328P_STATE_SCHEMA_VERSION / SCHEMA_VERSION; then update this hash."
    );
}
