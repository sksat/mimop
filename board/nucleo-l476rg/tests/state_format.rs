use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_l476rg::NucleoL476rgSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoL476rgSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-l476rg");
    assert_eq!(header.schema_version, 3);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "69fe991b27d5829e70dc1eaa8f37be22e788df0bbbf61af7f42c316b3d943e44",
        "payload layout changed; bump board schema before updating this hash"
    );
}
