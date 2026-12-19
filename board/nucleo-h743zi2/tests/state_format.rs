use essiun_core::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use essiun_nucleo_h743zi2::NucleoH743zi2System;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2System::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 7);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "52d0965fb973e328f8627640f347b38ec138965d6ccd48fc6f5595713fd4f3f8",
        "payload layout changed; bump board schema before updating this hash"
    );
}

#[test]
fn rejects_schema_six_before_decoding_payload() {
    use essiun_core::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "nucleo-h743zi2",
            variant: &[],
            schema_version: 6,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        NucleoH743zi2System::new().restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 7,
            actual: 6
        })
    ));
}
