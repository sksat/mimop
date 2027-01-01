use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rb::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 21);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "dfdab7d82946d0d4ff85bcdf7f0ffc2f97cdaebb2a619fa9260ba9ec3040ac8b",
        "payload layout changed; bump board schema before updating this hash"
    );
}
