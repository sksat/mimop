use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rbSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 5);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "20033bcf059c8e10f382e216492dd58b563856f9cdeebd40d29553849f31f860",
        "payload layout changed; bump board schema before updating this hash"
    );
}
