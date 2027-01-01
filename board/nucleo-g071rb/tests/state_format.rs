use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rb::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 19);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "eceef1ce947837ea89b3d2a8a3e1d818b0fca79b3a77ce45d9ef315976b23a1c",
        "payload layout changed; bump board schema before updating this hash"
    );
}
