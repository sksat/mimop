use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rb::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 13);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "5f8244a3b311c5c3381a87f358d49b44e4eaaa53755e6f836897c6f60f1a071d",
        "payload layout changed; bump board schema before updating this hash"
    );
}
