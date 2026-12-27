use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rbSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 7);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "13aad82803ceb27fef4473eeb741cf19481005d2b529407482333f5acaf9a63f",
        "payload layout changed; bump board schema before updating this hash"
    );
}
