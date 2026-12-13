use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_h743zi2::NucleoH743zi2System;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2System::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 3);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "92cd373a6ad9456a5e6d22f96f3c07fb6516f0421e912e4714b57f4d3a48c66c",
        "payload layout changed; bump board schema before updating this hash"
    );
}
