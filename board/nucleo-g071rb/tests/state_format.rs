use mimop_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_g071rb::NucleoG071rbSystem;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoG071rbSystem::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-g071rb");
    assert_eq!(header.schema_version, 9);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "8a502d33ebc343ab031dbe2b868abb635da0575c763f0fa38cfde9c53dab9500",
        "payload layout changed; bump board schema before updating this hash"
    );
}
