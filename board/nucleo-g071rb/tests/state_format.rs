use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rb;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rb::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 15);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "b56c8e6a535026bcc307915d1014c4d6e11270852de9b3cb2d44a1c0d6176a5a",
        "payload layout changed; bump board schema before updating this hash"
    );
}
