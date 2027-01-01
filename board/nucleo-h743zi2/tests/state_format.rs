use mimop::state::{SaveState, firmware_fingerprint, peek_state_header, state_payload_bytes};
use mimop_nucleo_h743zi2::NucleoH743zi2;

#[test]
fn default_header_and_payload_hash() {
    let bytes = NucleoH743zi2::new().save_state().unwrap();
    let header = peek_state_header(&bytes).unwrap();
    assert_eq!(header.id, "nucleo-h743zi2");
    assert_eq!(header.schema_version, 38);
    let hash = firmware_fingerprint(&state_payload_bytes(&bytes).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert_eq!(
        hash, "855b7e65b1a98b9b1d98f46dc7540f3df35d2018bc942772013641bf002a9edc",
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
        Err(StateError::SchemaMismatch { actual: 36, .. })
    ));
}
