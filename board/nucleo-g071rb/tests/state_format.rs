use mimop_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rbSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 11);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "6665b4c2f6075caa55e75b162056a2d51cdbd484ff634fb79794992f5b8300f5",
        "payload layout changed; bump board schema before updating this hash"
    );
}
