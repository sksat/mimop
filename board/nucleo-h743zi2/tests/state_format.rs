use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_h743zi2::NucleoH743zi2;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 37);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "39a473e85998a0cfd6dad5eff94bf6c5fa714a08f3876ecff1eaecd40f5eb942",
        "payload layout changed; bump board schema before updating this hash"
    );
}

#[test]
fn rejects_schema_36_before_decoding_payload() {
    use mimop::state::{StateError, StateMeta, encode_state};
    let bytes = encode_state(
        StateMeta {
            id: "nucleo-h743zi2",
            variant: &[],
            schema_version: 36,
            firmware_fingerprint: None,
        },
        &(),
    )
    .unwrap();
    assert!(matches!(
        NucleoH743zi2::new().restore_state(&bytes),
        Err(StateError::SchemaMismatch {
            expected: 37,
            actual: 36
        })
    ));
}
