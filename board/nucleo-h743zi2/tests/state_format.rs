use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_h743zi2::NucleoH743zi2System;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2System::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 2);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "e8686fabce08db4cf5ff5637f9044cc1a91ef230946c3e8f554514a82b1ddc86",
        "payload layout changed; bump board schema before updating this hash"
    );
}
