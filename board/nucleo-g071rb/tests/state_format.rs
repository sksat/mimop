use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rb::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 14);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "2ce0ae2195c0862ffc9ac59412fa67aacbac93751c8b43c8007b9714319f8bb0",
        "payload layout changed; bump board schema before updating this hash"
    );
}
